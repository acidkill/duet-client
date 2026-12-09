#pragma once
#include <QObject>
#include <QVariantMap>
class Backend : public QObject {
    Q_OBJECT
    Q_PROPERTY(QString state READ state NOTIFY changed)
    Q_PROPERTY(QString detail READ detail NOTIFY changed)
public:
    explicit Backend(QObject *parent = nullptr);
    QString state() const { return m_state; }
    QString detail() const { return m_detail; }
    Q_INVOKABLE void start(const QString &mode);
    Q_INVOKABLE void stop();
signals:
    void changed();
private slots:
    void propertiesChanged(const QString &interface, const QVariantMap &, const QStringList &);
    void ownerChanged(const QString &, const QString &, const QString &owner);
private:
    void refresh();
    void unavailable();
    void call(const QString &method, const QVariantList &args = {});
    QString m_state = "unavailable", m_detail;
    quint64 m_generation = 0;
};
