#include "backend.h"
#include <QDBusConnection>
#include <QDBusMessage>
#include <QDBusPendingCallWatcher>
#include <QDBusPendingReply>
#include <QDBusServiceWatcher>
namespace {
const QString service = QStringLiteral("io.github.acidkill.DuetLinux1");
const QString path = QStringLiteral("/io/github/acidkill/DuetLinux1");
const QString properties = QStringLiteral("org.freedesktop.DBus.Properties");
}
Backend::Backend(QObject *parent) : QObject(parent) {
    auto bus = QDBusConnection::sessionBus();
    bus.connect(service, path, properties, QStringLiteral("PropertiesChanged"),
                this, SLOT(propertiesChanged(QString,QVariantMap,QStringList)));
    auto *watcher = new QDBusServiceWatcher(service, bus, QDBusServiceWatcher::WatchForOwnerChange, this);
    connect(watcher, &QDBusServiceWatcher::serviceOwnerChanged, this, &Backend::ownerChanged);
    refresh();
}
void Backend::refresh() {
    const quint64 generation = ++m_generation;
    auto message = QDBusMessage::createMethodCall(service, path, properties, QStringLiteral("GetAll"));
    message << service;
    auto *watcher = new QDBusPendingCallWatcher(QDBusConnection::sessionBus().asyncCall(message), this);
    connect(watcher, &QDBusPendingCallWatcher::finished, this, [this, generation](QDBusPendingCallWatcher *pending) {
        QDBusPendingReply<QVariantMap> reply = *pending;
        pending->deleteLater();
        if (generation != m_generation) return;
        if (reply.isError()) { unavailable(); return; }
        const auto values = reply.value();
        const QString state = values.value(QStringLiteral("State")).toString();
        if (state != "idle" && state != "connecting" && state != "clone" && state != "extend" && state != "error") {
            unavailable(); return;
        }
        m_state = state;
        m_detail = values.value(QStringLiteral("Detail")).toString();
        emit changed();
    });
}
void Backend::unavailable() {
    ++m_generation;
    m_state = QStringLiteral("unavailable");
    m_detail.clear();
    emit changed();
}
void Backend::propertiesChanged(const QString &interface, const QVariantMap &, const QStringList &) {
    if (interface == service) refresh();
}
void Backend::ownerChanged(const QString &, const QString &, const QString &owner) {
    if (owner.isEmpty()) unavailable(); else refresh();
}
void Backend::call(const QString &method, const QVariantList &args) {
    auto message = QDBusMessage::createMethodCall(service, path, service, method);
    message.setArguments(args);
    auto *watcher = new QDBusPendingCallWatcher(QDBusConnection::sessionBus().asyncCall(message), this);
    connect(watcher, &QDBusPendingCallWatcher::finished, this, [this](QDBusPendingCallWatcher *pending) {
        pending->deleteLater();
        refresh();
    });
}
void Backend::start(const QString &mode) {
    if (mode == "clone" || mode == "extend") call(QStringLiteral("Start"), {mode});
}
void Backend::stop() { call(QStringLiteral("Stop")); }
