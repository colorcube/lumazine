// C++ side of the lumazine-ffi bridge: one Bridge owns the Rust shell model and is shared by
// the main window, the canvas, the docks and the dialogs of lumazine-kde.
//
// Every change goes through op() (crates/shell/src/ops.rs); it emits changed() once the
// model's generation moved, so all views refresh from the view-model queries
// (crates/shell/src/vm.rs). Texts come translated from Rust via T().
#pragma once

#include "lumazine_ffi.h"

#include "common/Tr.h"

#include <QImage>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QJsonValue>
#include <QObject>
#include <QString>

namespace lumazine {

using lumaprint::fmtNum;
using lumaprint::T;
using lumaprint::Tf;

/// Translates an English UI text with LumaZine's and LumaPrint's tables (registered at start
/// with lumaprint::setTranslator()).
QString translateWithFfi(const char* english);

class Bridge : public QObject {
    Q_OBJECT
public:
    explicit Bridge(bool persistSettings, QObject* parent = nullptr);
    ~Bridge() override;

    Bridge(const Bridge&) = delete;
    Bridge& operator=(const Bridge&) = delete;

    /// Runs operation `name` and emits changed() when the model changed.
    QJsonValue op(const char* name, const QJsonValue& args = QJsonValue());
    /// Like op(), without the change notification (pointer moves during a drag, hover).
    QJsonValue opQuiet(const char* name, const QJsonValue& args = QJsonValue());

    /// Named view-model query.
    QJsonValue query(const char* name, const QJsonValue& args = QJsonValue());
    QJsonObject queryObject(const char* name, const QJsonValue& args = QJsonValue()) {
        return query(name, args).toObject();
    }
    QJsonArray queryArray(const char* name, const QJsonValue& args = QJsonValue()) {
        return query(name, args).toArray();
    }

    /// 16-bit RGBA canvas preview in the display colour space.
    QImage renderCanvas(int dpi);
    /// 8-bit sRGB thumbnail of a spread.
    QImage spreadThumbnail(int index, int longPx);
    /// 8-bit sRGB thumbnail of a pool photo.
    QImage poolThumbnail(quint64 id, int maxW, int maxH);
    /// A text frame of the active spread as RGBA (straight alpha).
    QImage textBox(quint64 slot, double pxPerMm);

    quint64 generation() const;

    /// Emits changed() if the model changed since the last call (also passes on notices).
    void notifyIfChanged();

signals:
    /// The document or view state changed; views re-query what they show.
    void changed();
    /// A message for the notification area.
    void notice(bool error, const QString& text);

private:
    LzShell* m_handle = nullptr;
    quint64 m_lastGeneration = 0;
};

/// JSON helpers.
inline QString str(const QJsonObject& o, const char* key) {
    return o.value(QLatin1String(key)).toString();
}
inline double num(const QJsonObject& o, const char* key, double fallback = 0.0) {
    const QJsonValue v = o.value(QLatin1String(key));
    return v.isDouble() ? v.toDouble() : fallback;
}
inline bool flag(const QJsonObject& o, const char* key) {
    return o.value(QLatin1String(key)).toBool();
}
inline QJsonObject obj(const QJsonObject& o, const char* key) {
    return o.value(QLatin1String(key)).toObject();
}
inline QJsonArray arr(const QJsonObject& o, const char* key) {
    return o.value(QLatin1String(key)).toArray();
}
inline QString K(const char* key) {
    return QString::fromLatin1(key);
}

} // namespace lumazine
