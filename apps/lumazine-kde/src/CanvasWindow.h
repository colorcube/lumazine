// The canvas of lumazine-kde: the active spread (editable) or a side of a print sheet.
// Surface, zoom, notice, rulers and textures come from lumaprint::CanvasBase (kde/common of
// LumaPrint), painted straight into the window as in lumaprint-kde. Frames, grid, handles, the text
// of the text frames (rasterized by Rust as it prints) and the caret are drawn over the
// preview with QPainter. Pointer events go to the shell model in spread millimetres.
#pragma once

#include "Bridge.h"
#include "common/CanvasBase.h"

#include <QHash>
#include <QJsonObject>
#include <QPointF>
#include <QRectF>

class QPainter;

namespace lumazine {

class CanvasWindow : public lumaprint::CanvasBase {
    Q_OBJECT
public:
    CanvasWindow(Bridge* bridge, const QColorSpace& space);
    ~CanvasWindow() override;

    /// Spread millimetres of a window position.
    QPointF toMm(const QPointF& pos) const;
    /// Drag events over the canvas (also forwarded from its window container). Drags that are
    /// not LumaZine payloads or files (a dock being moved) go to the fallback widget.
    bool handleDragEvent(QEvent* ev, bool forward = true) override;

    /// Re-reads the model (on Bridge::changed()).
    void refreshFromModel();

signals:
    /// Right-click: `context` from the "canvas.context" operation (null: empty paper).
    void contextMenuRequested(const QJsonValue& context, const QPoint& globalPos);
    /// Image files or folders dropped, onto frame `slot` (-1: none).
    void filesDropped(const QStringList& paths, qint64 slot);

protected:
    void updateLayout() override;
    void paintCanvas(QPainter& p) override;
    QString backdropTone() const override;
    void renderPreviews() override;
    void viewChanged() override { refreshOverlay(); }
    bool event(QEvent* ev) override;
    void mousePressEvent(QMouseEvent* event) override;
    void mouseMoveEvent(QMouseEvent* event) override;
    void mouseReleaseEvent(QMouseEvent* event) override;
    void mouseDoubleClickEvent(QMouseEvent* event) override;
    void wheelEvent(QWheelEvent* event) override;
    void keyPressEvent(QKeyEvent* event) override;

private:
    bool spreadMode() const;
    bool editingText() const;
    bool handleTextKey(QKeyEvent* event);
    void paintSpreadOverlay(QPainter& p);
    QRectF mmRect(const QJsonValue& r) const;
    double mmPerPx() const { return 1.0 / std::max(0.01, m_scale); }
    QJsonObject pointerArgs(const QPointF& pos, Qt::KeyboardModifiers mods) const;
    void refreshOverlay();

    Bridge* m_bridge;

    // model snapshot
    QJsonObject m_state;
    QJsonObject m_overlay;
    QSizeF m_sizeMm{280, 140};
    QString m_renderKey;

    // preview texture
    GLuint m_tex = 0;
    QString m_texKey;
    int m_texDpi = 0;

    // text frames as images: slot -> (key, px per mm, image)
    struct TextImage {
        QString key;
        double ppm = 0.0;
        QImage image;
    };
    QHash<qint64, TextImage> m_textImages;

    // pointer
    enum class Press { None, Canvas, Pan };
    Press m_press = Press::None;
    QPointF m_pressPos;
    QPointF m_lastPos;
    QPointF m_hoverPos{-1e6, -1e6};
    bool m_dragStarted = false;
    bool m_internalDrag = false;
    QPointF m_dropPos;
    bool m_dropActive = false;
};

} // namespace lumazine
