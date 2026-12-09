pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Io

QtObject {
  id: root

  readonly property string homeDirectory: Quickshell.env("HOME") || ""
  readonly property string enginePath: homeDirectory.startsWith("/") ? homeDirectory + "/.local/bin/duet-engine" : ""
  readonly property string sessionState: observedState
  readonly property string detail: actionFailed ? "action-failed" : observedDetail
  readonly property bool pending: action.running

  property string observedState: "unavailable"
  property string observedDetail: "engine-unavailable"
  property bool actionFailed: false
  property bool restartWatcher: false

  function update(line: string): void {
    // These are protocol tokens, never display strings or command arguments.
    const match = /^(idle|connecting|clone|extend|error) (none|engine-unavailable|engine-activatable|session-failed|duet-port-refused|ipad-usb-unavailable)$/.exec(line);
    if (!match)
      return;
    if ((match[2] === "engine-unavailable" || match[2] === "engine-activatable") && match[1] !== "idle")
      return;
    if ((["session-failed", "duet-port-refused", "ipad-usb-unavailable"].includes(match[2])) !== (match[1] === "error"))
      return;
    root.actionFailed = false;
    root.observedState = match[2] === "engine-unavailable" ? "unavailable" : match[1];
    root.observedDetail = match[2] === "engine-activatable" ? "none" : match[2];
  }

  function request(command: string): void {
    if (!root.enginePath)
      return;
    if (command === "retry-watch") {
      if (watcher.running) {
        root.restartWatcher = true;
        watcher.running = false;
      } else {
        watcher.running = true;
      }
      return;
    }
    if (root.pending)
      return;
    const starting = command === "clone" || command === "extend";
    const stopping = command === "disconnect";
    if (starting && root.sessionState !== "idle" && root.sessionState !== "error")
      return;
    if (stopping && !["connecting", "clone", "extend"].includes(root.sessionState))
      return;
    if (!starting && !stopping)
      return;
    root.actionFailed = false;
    action.command = [root.enginePath, command];
    action.running = true;
  }

  property Process watcher: Process {
    command: [root.enginePath, "watch", "--details"]
    Component.onCompleted: running = root.enginePath !== ""
    stdout: SplitParser {
      onRead: line => root.update(line)
    }
    onExited: {
      root.observedState = "unavailable";
      root.observedDetail = "engine-unavailable";
      root.actionFailed = false;
      if (root.restartWatcher) {
        root.restartWatcher = false;
        Qt.callLater(() => root.watcher.running = true);
      }
    }
  }

  property Process action: Process {
    property bool launched: false

    onStarted: launched = true
    onRunningChanged: {
      // Quickshell does not emit exited when the executable cannot spawn.
      if (!running) {
        if (!launched)
          root.actionFailed = true;
        launched = false;
      }
    }
    onExited: (exitCode, exitStatus) => {
      if (exitCode !== 0 || exitStatus !== 0)
        root.actionFailed = true;
    }
  }
}
