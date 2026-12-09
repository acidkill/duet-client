import QtQuick
import QtQuick.Controls
import QtQuick.Controls.Material
import QtQuick.Layouts
ApplicationWindow {
    id: win
    width: 640; height: 460
    minimumWidth: 520; minimumHeight: 360
    visible: true
    title: "Duet Linux"
    color: theme.background
    Material.theme: theme.light ? Material.Light : Material.Dark
    Material.accent: theme.accent
    Material.background: theme.background
    Material.foreground: theme.foreground
    Shortcut { sequence: "?"; onActivated: help.opened ? help.close() : help.open() }
    Shortcut { sequence: "Q"; onActivated: Qt.quit() }
    Shortcut { sequence: "Space"; onActivated: backend.start("clone") }
    Item {
        anchors.fill: parent
        LayoutMirroring.enabled: Qt.application.layoutDirection === Qt.RightToLeft
        LayoutMirroring.childrenInherit: true
        ColumnLayout {
            anchors.centerIn: parent
            width: Math.min(parent.width - 48, 520)
            spacing: 20
            Label { text: "Duet Linux"; font.pixelSize: 30; font.bold: true; Layout.alignment: Qt.AlignHCenter }
            Label {
                objectName: "status"
                Layout.fillWidth: true
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.WordWrap
                text: backend.state === "idle" ? qsTr("Disconnected")
                    : backend.state === "connecting" ? qsTr("Connecting")
                    : backend.state === "clone" ? qsTr("Cloning")
                    : backend.state === "extend" ? qsTr("Extending")
                    : backend.state === "error" ? qsTr("Connection error")
                    : qsTr("Engine unavailable")
                font.pixelSize: 20
                Accessible.name: text
            }
            Label {
                objectName: "detail"
                textFormat: Text.PlainText
                Layout.fillWidth: true
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.WordWrap
                visible: text.length > 0
                text: backend.detail === "compatibility-unverified" ? qsTr("Duet compatibility is not verified yet.")
                    : backend.detail === "duet-port-refused" ? qsTr("Connect and unlock your iPad, then open Duet and keep it in the foreground.")
                    : backend.detail && backend.detail !== "none" ? qsTr("Engine detail: %1").arg(backend.detail) : ""
            }
            RowLayout {
                Layout.alignment: Qt.AlignHCenter
                spacing: 12
                Button { objectName: "cloneButton"; text: qsTr("Clone"); Material.roundedScale: theme.radius; onClicked: backend.start("clone") }
                Button { objectName: "extendButton"; text: qsTr("Extend"); Material.roundedScale: theme.radius; onClicked: backend.start("extend") }
                Button { objectName: "stopButton"; text: qsTr("Disconnect"); Material.roundedScale: theme.radius; onClicked: backend.stop() }
            }
        }
    }
    Popup {
        id: help
        objectName: "help"
        anchors.centerIn: Overlay.overlay
        modal: true; focus: true; padding: 24
        background: Rectangle { color: theme.background; border.color: theme.colors.selection; radius: theme.radius }
        ColumnLayout {
            LayoutMirroring.enabled: Qt.application.layoutDirection === Qt.RightToLeft
            LayoutMirroring.childrenInherit: true
            Label { text: qsTr("Space — Clone") }
            Label { text: qsTr("? — Show or hide shortcuts") }
            Label { text: qsTr("Q — Quit") }
        }
    }
}
