use std::io::{self, BufReader, Bytes, Read};

const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;
const MAX_PARAMETER_SET_BYTES: usize = u16::MAX as usize;
const MAX_DIMENSION: u32 = 16_384;
const HEADER_BYTES: usize = 32;
const BUNDLE_FIELDS_BYTES: usize = 48;
const MIRRORED_FLAG: u64 = 8;

/// Reads x264 Annex B with AUDs and no B frames. On error, discard the stream.
pub(crate) struct AvcFrames<R> {
    input: Bytes<BufReader<R>>,
    dimensions: [u32; 2],
    mirrored: bool,
    in_nal: bool,
    in_access_unit: bool,
    sps: Vec<u8>,
    pps: Vec<u8>,
    tick: u64,
}

impl<R: Read> AvcFrames<R> {
    pub(crate) fn new(reader: R, width: u32, height: u32, mirrored: bool) -> io::Result<Self> {
        if ![width, height]
            .into_iter()
            .all(|n| (1..=MAX_DIMENSION).contains(&n))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid AVC dimensions",
            ));
        }
        Ok(Self {
            input: BufReader::new(reader).bytes(),
            dimensions: [width, height],
            mirrored,
            in_nal: false,
            in_access_unit: false,
            sps: Vec::new(),
            pps: Vec::new(),
            tick: 0,
        })
    }

    /// Returns the type-200 payload. The next AUD closes the current access unit.
    pub(crate) fn next_frame(&mut self) -> io::Result<Option<Vec<u8>>> {
        let mut sample = Vec::new();
        let mut bytes = 0;
        loop {
            let Some((nal, consumed)) = self.next_nal()? else {
                if !self.in_access_unit {
                    return Ok(None);
                }
                self.in_access_unit = false;
                break;
            };
            bytes += consumed;
            if bytes > MAX_FRAME_BYTES {
                return Err(invalid("Annex B access unit is too large"));
            }
            let kind = nal[0] & 31;
            if nal.len() < 2 || nal[0] & 0x80 != 0 || !(1..=23).contains(&kind) {
                return Err(invalid("invalid H.264 NAL unit"));
            }
            if kind == 9 {
                if nal.len() != 2 {
                    return Err(invalid("invalid H.264 access unit delimiter"));
                }
                if self.in_access_unit {
                    break;
                }
                self.in_access_unit = true;
                continue;
            }
            if !self.in_access_unit {
                return Err(invalid("Annex B access unit lacks a delimiter"));
            }
            match kind {
                1 | 5 => {
                    if sample.len() + 4 + nal.len() > MAX_FRAME_BYTES {
                        return Err(invalid("AVCC sample is too large"));
                    }
                    sample.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                    sample.extend_from_slice(&nal);
                }
                7 | 8 => {
                    if nal.len() > MAX_PARAMETER_SET_BYTES {
                        return Err(invalid("H.264 parameter set is too large"));
                    }
                    // shortcut: one SPS/PPS pair for x264, revisit for multiple active sets.
                    if kind == 7 {
                        self.sps = nal;
                    } else {
                        self.pps = nal;
                    }
                }
                2..=4 | 19..=21 => return Err(invalid("unsupported H.264 slice type")),
                _ => {}
            }
        }

        if sample.is_empty() || self.sps.is_empty() || self.pps.is_empty() {
            return Err(invalid("AVC frame lacks slices or SPS/PPS"));
        }
        let body_len = BUNDLE_FIELDS_BYTES + self.sps.len() + self.pps.len() + sample.len();
        if HEADER_BYTES + body_len > MAX_FRAME_BYTES {
            return Err(invalid("AVC frame is too large"));
        }
        self.tick = self
            .tick
            .checked_add(1)
            .ok_or_else(|| invalid("AVC tick overflow"))?;
        let mut frame = Vec::with_capacity(HEADER_BYTES + body_len);
        frame.extend_from_slice(&0u32.to_be_bytes());
        for dimension in self.dimensions {
            frame.extend_from_slice(&dimension.to_be_bytes());
        }
        frame.extend_from_slice(&0u32.to_be_bytes());
        frame.extend_from_slice(&(body_len as u64).to_be_bytes());
        frame.extend_from_slice(&(if self.mirrored { MIRRORED_FLAG } else { 0 }).to_be_bytes());
        frame.extend_from_slice(&2u64.to_le_bytes());
        for set in [&self.sps, &self.pps] {
            frame.extend_from_slice(&(set.len() as u64).to_le_bytes());
            frame.extend_from_slice(set);
        }
        for value in [self.tick, self.tick, sample.len() as u64] {
            frame.extend_from_slice(&value.to_le_bytes());
        }
        frame.extend_from_slice(&sample);
        Ok(Some(frame))
    }

    fn next_nal(&mut self) -> io::Result<Option<(Vec<u8>, usize)>> {
        let mut nal = Vec::new();
        let mut zeros = 0;
        let mut consumed = 0;
        for byte in self.input.by_ref() {
            let byte = byte?;
            consumed += 1;
            if consumed > MAX_FRAME_BYTES {
                return Err(invalid("Annex B NAL unit is too large"));
            }
            if byte == 0 {
                zeros += 1;
            } else if byte == 1 && zeros >= 2 {
                if self.in_nal {
                    return if nal.is_empty() {
                        Err(invalid("empty Annex B NAL unit"))
                    } else {
                        Ok(Some((nal, consumed)))
                    };
                }
                self.in_nal = true;
                zeros = 0;
            } else if self.in_nal {
                nal.resize(nal.len() + zeros, 0);
                nal.push(byte);
                zeros = 0;
            } else {
                return Err(invalid("missing Annex B start code"));
            }
        }
        if std::mem::take(&mut self.in_nal) {
            if nal.is_empty() {
                return Err(invalid("empty final Annex B NAL unit"));
            }
            return Ok(Some((nal, consumed)));
        }
        if consumed != 0 {
            return Err(invalid("missing Annex B start code"));
        }
        Ok(None)
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STREAM: &[u8] = b"\x00\x00\x00\x01\x09\xf0\
        \x00\x00\x01\x68\xee\
        \x00\x00\x00\x01\x67\x42\
        \x00\x00\x01\x06\xff\
        \x00\x00\x01\x65\x88\x00\x00\x03\x01\
        \x00\x00\x01\x65\x89\
        \x00\x00\x00\x01\x09\x30\
        \x00\x00\x01\x41\xe0\x00\x00";

    #[test]
    fn packages_idr_and_delta_with_cached_sets_and_frame_ticks() {
        for split in 0..=STREAM.len() {
            let mut frames =
                AvcFrames::new(STREAM[..split].chain(&STREAM[split..]), 1180, 820, true).unwrap();
            let first = frames.next_frame().unwrap().unwrap();
            assert_eq!(
                &first[..16],
                &[0, 0, 0, 0, 0, 0, 4, 156, 0, 0, 3, 52, 0, 0, 0, 0]
            );
            assert_eq!(&first[16..24], &68u64.to_be_bytes());
            assert_eq!(&first[24..32], &8u64.to_be_bytes());
            assert_eq!(
                &first[32..60],
                b"\x02\0\0\0\0\0\0\0\x02\0\0\0\0\0\0\0\x67\x42\x02\0\0\0\0\0\0\0\x68\xee"
            );
            assert_eq!(&first[60..68], &1u64.to_le_bytes());
            assert_eq!(&first[68..76], &1u64.to_le_bytes());
            assert_eq!(&first[76..84], &16u64.to_le_bytes());
            assert_eq!(
                &first[84..],
                b"\0\0\0\x06\x65\x88\x00\x00\x03\x01\0\0\0\x02\x65\x89"
            );

            let delta = frames.next_frame().unwrap().unwrap();
            assert_eq!(&delta[16..24], &58u64.to_be_bytes());
            assert_eq!(&delta[32..60], &first[32..60]);
            assert_eq!(&delta[60..68], &2u64.to_le_bytes());
            assert_eq!(&delta[68..76], &2u64.to_le_bytes());
            assert_eq!(&delta[76..84], &6u64.to_le_bytes());
            assert_eq!(&delta[84..], b"\0\0\0\x02\x41\xe0");
            assert!(frames.next_frame().unwrap().is_none());
        }
    }

    #[test]
    fn extend_clears_mirror_flag_and_dimensions_are_checked() {
        let mut frames = AvcFrames::new(STREAM, 1920, 1080, false).unwrap();
        let frame = frames.next_frame().unwrap().unwrap();
        assert_eq!(&frame[4..8], &1920u32.to_be_bytes());
        assert_eq!(&frame[8..12], &1080u32.to_be_bytes());
        assert_eq!(&frame[24..32], &0u64.to_be_bytes());
        assert!(AvcFrames::new(STREAM, 0, 1080, false).is_err());
        assert!(AvcFrames::new(STREAM, 1920, MAX_DIMENSION + 1, false).is_err());
    }

    #[test]
    fn rejects_malformed_annex_b() {
        for input in [
            &b"\0\0"[..],
            &b"\0\0\x01"[..],
            &b"\0\0\x01\0\0\x01\x09\xf0"[..],
            &b"\0\0\x01\x65\x88"[..],
            &b"\0\0\x01\x09\xf0\0\0\x01\x65\x88"[..],
            &b"\0\0\x01\x09\xf0\0\0\x01\x67\x42\0\0\x01\x68\xee"[..],
            &b"\0\0\x01\x09\xf0\0\0\x01\xe5\x88"[..],
        ] {
            let mut frames = AvcFrames::new(input, 1180, 820, false).unwrap();
            assert_eq!(
                frames.next_frame().unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
        }
    }

    #[test]
    fn rejects_oversized_nals_access_units_and_parameter_sets() {
        let mut unbounded = AvcFrames::new(
            (&b"\0\0\x01\x09\xf0\0\0\x01\x65"[..]).chain(io::repeat(0xff)),
            1180,
            820,
            false,
        )
        .unwrap();
        assert_eq!(
            unbounded.next_frame().unwrap_err().to_string(),
            "Annex B NAL unit is too large"
        );

        for (kind, size, copies, expected) in [
            (
                0x67,
                MAX_PARAMETER_SET_BYTES,
                1,
                "H.264 parameter set is too large",
            ),
            (
                0x06,
                MAX_FRAME_BYTES / 3,
                3,
                "Annex B access unit is too large",
            ),
        ] {
            let mut input = b"\0\0\x01\x09\xf0".to_vec();
            for _ in 0..copies {
                input.extend_from_slice(&[0, 0, 1, kind]);
                input.resize(input.len() + size, 0xff);
            }
            let mut frames = AvcFrames::new(&input[..], 1180, 820, false).unwrap();
            assert_eq!(frames.next_frame().unwrap_err().to_string(), expected);
        }
    }
}
