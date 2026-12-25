import QtQuick
import Quickshell
import Quickshell.Io

// Keeps the anydrop daemon running while this plugin is enabled. The daemon is a systemd unit of its own: a drop zone
// that hangs would swallow clicks, so systemd watches it, and it does not depend on the shell staying up.
// manifest.json sets keepLoaded, so that saving a file of some other plugin does not restart the daemon.
Item {
  id: root

  property var manifest: null

  // Set once the plugin is loaded, and changed by `omarchy plugin update`.
  readonly property string version: manifest ? String(manifest.version) : ""
  onVersionChanged: if (version !== "") start.running = true

  Process {
    id: start
    command: ["bash", decodeURIComponent(Qt.resolvedUrl("run").toString().replace("file://", "")), "start"]
  }

  // Not through the script: `omarchy plugin remove` deletes this folder at the same time.
  Component.onDestruction: {
    start.running = false
    Quickshell.execDetached(["sh", "-c", "systemctl --user stop anydrop.service; systemctl --user reset-failed anydrop.service"])
  }
}
