#include "Bridge.h"

#include <algorithm>
#include <cmath>

namespace lumazine {

namespace {

QString takeString(char* raw) {
    if (!raw) {
        return {};
    }
    QString s = QString::fromUtf8(raw);
    lz_string_free(raw);
    return s;
}

QByteArray toJson(const QJsonValue& value) {
    if (value.isUndefined() || value.isNull()) {
        return QByteArrayLiteral("null");
    }
    if (value.isObject()) {
        return QJsonDocument(value.toObject()).toJson(QJsonDocument::Compact);
    }
    if (value.isArray()) {
        return QJsonDocument(value.toArray()).toJson(QJsonDocument::Compact);
    }
    // Scalars: wrap in an array and strip the brackets.
    QByteArray a = QJsonDocument(QJsonArray{value}).toJson(QJsonDocument::Compact);
    return a.mid(1, a.size() - 2);
}

QJsonValue parseJson(const QString& text) {
    if (text.isEmpty()) {
        return {};
    }
    const QByteArray wrapped = QByteArray("[") + text.toUtf8() + QByteArray("]");
    const QJsonDocument doc = QJsonDocument::fromJson(wrapped);
    if (!doc.isArray() || doc.array().isEmpty()) {
        return {};
    }
    return doc.array().first();
}

/// Wraps the pixels of `img` in a QImage without copying them; the QImage frees them through
/// lz_image_free when its last copy goes away. `img` is empty afterwards.
QImage takeImage(LzImage& img) {
    const qsizetype w = img.width;
    const qsizetype h = img.height;
    const qsizetype bpp = img.bytes_per_channel == 2 ? 8 : 4;
    const bool valid = img.data && w > 0 && h > 0 && w <= 32767 && h <= 32767 &&
                       (img.bytes_per_channel == 1 || img.bytes_per_channel == 2) &&
                       img.len >= static_cast<size_t>(w * h * bpp);
    if (!valid) {
        lz_image_free(&img);
        return {};
    }
    auto* owned = new LzImage(img);
    img = LzImage{};
    return QImage(
        owned->data, static_cast<int>(w), static_cast<int>(h), w * bpp,
        bpp == 8 ? QImage::Format_RGBA64 : QImage::Format_RGBA8888,
        [](void* info) {
            auto* image = static_cast<LzImage*>(info);
            lz_image_free(image);
            delete image;
        },
        owned);
}

} // namespace

QString translateWithFfi(const char* english) {
    if (!english) {
        return {};
    }
    char* raw = lz_tr(english);
    if (!raw) {
        return QString::fromUtf8(english);
    }
    return takeString(raw);
}

Bridge::Bridge(bool persistSettings, QObject* parent)
    : QObject(parent), m_handle(lz_create(persistSettings)) {
    m_lastGeneration = generation();
}

Bridge::~Bridge() {
    if (m_handle) {
        lz_destroy(m_handle);
        m_handle = nullptr;
    }
}

QJsonValue Bridge::opQuiet(const char* name, const QJsonValue& args) {
    const QByteArray json = toJson(args);
    return parseJson(takeString(lz_op(m_handle, name, json.constData())));
}

QJsonValue Bridge::op(const char* name, const QJsonValue& args) {
    const QJsonValue result = opQuiet(name, args);
    notifyIfChanged();
    return result;
}

QJsonValue Bridge::query(const char* name, const QJsonValue& args) {
    const QByteArray json = toJson(args);
    return parseJson(takeString(lz_query(m_handle, name, json.constData())));
}

QImage Bridge::renderCanvas(int dpi) {
    LzImage img{};
    lz_render_canvas(m_handle, static_cast<uint32_t>(std::max(1, dpi)), &img);
    return takeImage(img);
}

QImage Bridge::spreadThumbnail(int index, int longPx) {
    LzImage img{};
    lz_spread_thumbnail(m_handle, static_cast<uint32_t>(std::max(0, index)),
                        static_cast<uint32_t>(std::max(16, longPx)), &img);
    return takeImage(img);
}

QImage Bridge::poolThumbnail(quint64 id, int maxW, int maxH) {
    LzImage img{};
    lz_pool_thumbnail(m_handle, id, static_cast<uint32_t>(std::max(1, maxW)),
                      static_cast<uint32_t>(std::max(1, maxH)), &img);
    return takeImage(img);
}

QImage Bridge::textBox(quint64 slot, double pxPerMm) {
    LzImage img{};
    lz_text_box(m_handle, slot, static_cast<float>(pxPerMm), &img);
    return takeImage(img);
}

quint64 Bridge::generation() const {
    return lz_generation(m_handle);
}

void Bridge::notifyIfChanged() {
    const QJsonArray list = query("notices").toArray();
    for (const QJsonValue& v : list) {
        const QJsonObject n = v.toObject();
        emit notice(flag(n, "error"), str(n, "text"));
    }
    const quint64 gen = generation();
    if (gen != m_lastGeneration) {
        m_lastGeneration = gen;
        emit changed();
    }
}

} // namespace lumazine
