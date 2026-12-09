pragma ComponentBehavior: Bound
import QtQuick
import qs.Commons
import qs.Commons as Commons
import qs.Ui

BarWidget {
  id: root
  moduleName: "acidkill.duet"
  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight
  property string previewState: ""
  property bool popupOpen: false
  property var session: bar && previewState === "" ? Session : null
  readonly property string shownState: previewState || (session ? session.sessionState : "unavailable")
  readonly property var icons: ({
      idle: "󰍹",
      connecting: "󰔟",
      clone: "󰍺",
      extend: "󰍹+",
      error: "󰀪",
      unavailable: "󰀪"
    })
  function close() {
    popupOpen = false;
  }
  function request(action) {
    if (!session || session.pending)
      return;
    if (action === "clone" || action === "extend")
      close();
    session.request(action);
  }
  component CardText: Text {
    property bool heading: false
    textFormat: Text.PlainText
    // qmllint disable missing-property
    color: Commons.Color.popups.text
    font.family: Style.font.family
    font.pixelSize: heading ? Style.font.subtitle : Style.font.body
    // qmllint enable missing-property
    wrapMode: Text.WordWrap
  }
  Commons.Translations {
    id: strings
    directory: Qt.resolvedUrl("i18n")
  }
  WidgetButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    text: root.icons[root.shownState] || root.icons.unavailable
    active: root.shownState !== "idle"
    tooltipText: strings.t(root.shownState)
    activeFocusOnTab: true
    Accessible.role: Accessible.Button
    Accessible.name: strings.t("title") + " · " + button.tooltipText
    Accessible.onPressAction: root.popupOpen = !root.popupOpen
    Keys.onReturnPressed: root.popupOpen = !root.popupOpen
    Keys.onEnterPressed: root.popupOpen = !root.popupOpen
    Keys.onSpacePressed: root.popupOpen = !root.popupOpen
    onPressed: function (mouseButton) {
      if (mouseButton === Qt.LeftButton)
        root.popupOpen = !root.popupOpen;
    }
    Rectangle {
      anchors.fill: parent
      anchors.margins: 1
      visible: button.activeFocus
      color: "transparent"
      border.color: button.foreground
      radius: Style.space(3)
    }
  }
  Loader {
    active: root.previewState === "" && !!root.bar
    sourceComponent: PopupCard {
      id: popup
      anchorItem: root
      bar: root.bar
      owner: root
      open: root.popupOpen
      contentWidth: popup.fittedContentWidth(Style.space(300))
      contentHeight: popup.fittedContentHeight(column.implicitHeight)
      onOpenChanged: if (open)
        Qt.callLater(function () {
          firstAction.forceActiveFocus();
        })
      FocusScope {
        id: column
        width: parent.width
        implicitHeight: content.implicitHeight
        Keys.onEscapePressed: root.close()
        Column {
          id: content
          width: parent.width
          spacing: Style.space(8)
          CardText {
            heading: true
            text: strings.t("title")
            font.bold: true
          }
          CardText {
            width: parent.width
            text: strings.t(root.shownState)
          }
          CardText {
            width: parent.width
            visible: root.session && root.session.detail !== "none" && root.session.detail !== ""
            text: strings.t(root.session && ["session-failed", "duet-port-refused", "ipad-usb-unavailable", "engine-unavailable", "action-failed"].includes(root.session.detail) ? root.session.detail : "session-failed")
          }
          CardText {
            width: parent.width
            visible: root.shownState === "connecting"
            text: strings.t("connecting-help")
          }
          Button {
            id: firstAction
            width: parent.width
            focusable: true
            enabled: root.session && !root.session.pending
            text: root.shownState === "connecting" ? strings.t("cancel-action") : root.shownState === "clone" || root.shownState === "extend" ? strings.t("disconnect-action") : root.shownState === "unavailable" ? strings.t("check-action") : strings.t("clone-action")
            Accessible.role: Accessible.Button
            Accessible.name: firstAction.text
            onClicked: root.request(root.shownState === "connecting" || root.shownState === "clone" || root.shownState === "extend" ? "disconnect" : root.shownState === "unavailable" ? "retry-watch" : "clone")
            KeyNavigation.down: secondAction.visible ? secondAction : firstAction
          }
          Button {
            id: secondAction
            width: parent.width
            visible: root.shownState === "idle" || root.shownState === "error"
            enabled: root.session && !root.session.pending
            focusable: true
            text: strings.t("extend-action")
            Accessible.role: Accessible.Button
            Accessible.name: secondAction.text
            onClicked: root.request("extend")
            KeyNavigation.up: firstAction
          }
        }
      }
    }
  }
}
