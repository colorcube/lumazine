#include "CanvasWindow.h"

#include "common/Widgets.h"

#include <QClipboard>
#include <QCursor>
#include <QDropEvent>
#include <QGuiApplication>
#include <QKeyEvent>
#include <QMimeData>
#include <QMouseEvent>
#include <QPainter>
#include <QStyleHints>
#include <QWheelEvent>
#include <QWidget>

#include <algorithm>
#include <cmath>

namespace lumazine {

namespace {

constexpr double kMargin = 40.0; // free space around the spread in Fit (room for the rulers)
constexpr double kWheelStep = 1.12;
constexpr double kHandleRadius = 14.0;
constexpr int kPreviewDpiSteps[] = {150, 225, 300, 400};

// Colours of the egui shell (crates/ui-egui and lumaprint-ui-kit handles).
const QColor kSelection(0, 122, 255);
const QColor kFrameGuide(78, 88, 104);
const QColor kTextFrame(195, 130, 255);
const QColor kGridGuide(90, 140, 220);
const QColor kSuccess(60, 180, 95);
const QColor kWarning(235, 160, 40);

} // namespace

QColor colorFromJsonValue(const QJsonValue& v);

namespace {

QColor withAlpha(QColor c, double a) {
    c.setAlphaF(a);
    return c;
}

using lumaprint::canvas::crispText;
using lumaprint::canvas::uiTextPx;

using lumaprint::canvas::dashedRect;

} // namespace

CanvasWindow::CanvasWindow(Bridge* bridge, const QColorSpace& space)
    : lumaprint::CanvasBase(space), m_bridge(bridge) {}

CanvasWindow::~CanvasWindow() {
    if (context() && isValid() && m_tex != 0) {
        makeCurrent();
        glDeleteTextures(1, &m_tex);
        doneCurrent();
    }
}

QString CanvasWindow::backdropTone() const {
    return m_state.value(QStringLiteral("canvas_backdrop")).toString();
}

// ------------------------------------------------------------------------------- model

bool CanvasWindow::spreadMode() const {
    return str(m_state, "mode") != QStringLiteral("Sheets");
}

bool CanvasWindow::editingText() const {
    return m_state.value(QStringLiteral("editing_text")).isDouble();
}

void CanvasWindow::refreshOverlay() {
    m_overlay = spreadMode()
                    ? m_bridge->queryObject("overlay", QJsonObject{{K("mm_per_px"), mmPerPx()}})
                    : QJsonObject();
}

void CanvasWindow::refreshFromModel() {
    m_state = m_bridge->queryObject("state");
    const QJsonArray size = m_bridge->queryArray("canvas_size");
    if (size.size() == 2) {
        m_sizeMm = QSizeF(std::max(10.0, size.at(0).toDouble()), std::max(10.0, size.at(1).toDouble()));
    }
    updateLayout();
    refreshOverlay();
    const QString key = m_bridge->query("render_key").toString();
    if (key != m_renderKey) {
        m_renderKey = key;
        schedulePreview();
    }
    update();
}

// ------------------------------------------------------------------------------- layout, zoom

void CanvasWindow::updateLayout() {
    const QRectF area(0, 0, width(), height());
    const double old = m_scale;
    layoutPaper(m_sizeMm, area.adjusted(kMargin, kMargin, -kMargin * 0.6, -kMargin * 0.6));
    if (std::abs(old - m_scale) > 1e-9) {
        schedulePreview(); // another preview resolution may fit
    }
}

QPointF CanvasWindow::toMm(const QPointF& pos) const {
    return QPointF((pos.x() - m_paper.left()) / m_scale, (pos.y() - m_paper.top()) / m_scale);
}

QRectF CanvasWindow::mmRect(const QJsonValue& v) const {
    const QJsonArray r = v.toArray();
    if (r.size() != 4) {
        return {};
    }
    return QRectF(m_paper.left() + r.at(0).toDouble() * m_scale, m_paper.top() + r.at(1).toDouble() * m_scale,
                  r.at(2).toDouble() * m_scale, r.at(3).toDouble() * m_scale);
}

// ------------------------------------------------------------------------------- preview

void CanvasWindow::renderPreviews() {
    if (!m_glReady || !isExposed()) {
        return;
    }
    const double needed = m_scale * devicePixelRatio() * 25.4;
    int dpi = kPreviewDpiSteps[3];
    for (int step : kPreviewDpiSteps) {
        if (step >= needed * 0.9) {
            dpi = step;
            break;
        }
    }
    // Never larger than the GPU takes.
    const double longMm = std::max(m_sizeMm.width(), m_sizeMm.height());
    dpi = std::min(dpi, static_cast<int>(std::floor((m_maxTextureSize - 32) * 25.4 / longMm)));
    if (m_tex != 0 && m_texKey == m_renderKey && m_texDpi == dpi) {
        return;
    }
    const QImage img = m_bridge->renderCanvas(dpi);
    makeCurrent();
    uploadTexture(m_tex, img);
    doneCurrent();
    m_texKey = m_renderKey;
    m_texDpi = dpi;
    update();
}

void CanvasWindow::paintCanvas(QPainter& p) {
    if (m_paper.isEmpty()) {
        return;
    }
    p.fillRect(m_paper.translated(4, 4), QColor(0, 0, 0, 70));
    p.fillRect(m_paper, Qt::white);
    if (m_tex != 0) {
        p.beginNativePainting();
        drawTexture(m_tex, m_paper);
        p.endNativePainting();
    }
    p.setPen(QPen(QColor(0, 0, 0, 60), 1.0));
    p.setBrush(Qt::NoBrush);
    p.drawRect(m_paper.adjusted(-0.5, -0.5, 0.5, 0.5));
    if (flag(m_state, "show_rulers")) {
        lumaprint::canvas::paintRulers(p, devicePixelRatio(), backdropTone(),
                                       lumaprint::canvas::Rulers{m_paper, m_sizeMm, m_scale, false, 10.0});
    }
    if (spreadMode()) {
        paintSpreadOverlay(p);
    }
}

void CanvasWindow::paintSpreadOverlay(QPainter& p) {
    if (m_overlay.isEmpty()) {
        return;
    }
    const qreal dpr = devicePixelRatio();
    const QPointF hover = m_hoverPos;

    // Spine: green on the centre spread (frames may cross it), orange elsewhere.
    const double spineX = m_paper.left() + num(m_overlay, "spine_x") * m_scale;
    QPen spine(flag(m_overlay, "center_spread") ? kSuccess : kWarning, 1.5, Qt::CustomDashLine);
    spine.setDashPattern({4.0, 2.7});
    p.setPen(spine);
    p.drawLine(QPointF(spineX, m_paper.top()), QPointF(spineX, m_paper.bottom()));
    // Active page (target of the page layouts): a bar below its half.
    const bool left = str(m_overlay, "active_side") == QStringLiteral("Left");
    const double y = m_paper.bottom() + 9.0;
    p.setPen(QPen(m_palette.color(QPalette::Highlight), 3.0, Qt::SolidLine, Qt::RoundCap));
    p.drawLine(QPointF((left ? m_paper.left() : spineX) + 2, y), QPointF((left ? spineX : m_paper.right()) - 2, y));

    // Layout grid.
    const QJsonObject grid = obj(m_overlay, "grid");
    if (!grid.isEmpty()) {
        const bool dashed = str(grid, "style") == QStringLiteral("DashedLines");
        for (const QJsonValue& pv : arr(grid, "pages")) {
            for (const QJsonValue& cv : arr(pv.toObject(), "cells")) {
                const QRectF r = mmRect(cv);
                if (dashed) {
                    dashedRect(p, r, withAlpha(kGridGuide, 0.75), 0.7, 3.0, 3.0);
                } else {
                    p.setPen(QPen(withAlpha(kGridGuide, 0.55), 0.6));
                    p.setBrush(withAlpha(kGridGuide, 0.06));
                    p.drawRect(r);
                }
            }
        }
    }

    const bool guides = flag(m_overlay, "show_guides");
    const QJsonArray frames = arr(m_overlay, "frames");
    const QJsonObject selection = obj(m_overlay, "selection");
    const qint64 selected = selection.isEmpty() ? -1 : static_cast<qint64>(num(selection, "slot", -1));
    QFont small = p.font();
    small.setPixelSize(static_cast<int>(uiTextPx()));
    p.setFont(small);

    // Text of the text frames, as it prints.
    const double ppm = m_scale * dpr;
    for (const QJsonValue& fv : frames) {
        const QJsonObject f = fv.toObject();
        if (str(f, "kind") != QStringLiteral("text") || flag(f, "empty")) {
            continue;
        }
        const qint64 slot = static_cast<qint64>(num(f, "slot"));
        TextImage& ti = m_textImages[slot];
        const QString key = str(f, "key");
        if (ti.key != key || std::abs(ti.ppm - ppm) > 1e-6) {
            ti.image = m_bridge->textBox(static_cast<quint64>(slot), ppm);
            ti.key = key;
            ti.ppm = ppm;
        }
        if (!ti.image.isNull()) {
            const QRectF r = mmRect(f.value(QStringLiteral("rect")));
            p.setOpacity(flag(f, "visible") ? 1.0 : 0.3);
            p.drawImage(QRectF(r.topLeft(), QSizeF(ti.image.width() / dpr, ti.image.height() / dpr)), ti.image);
            p.setOpacity(1.0);
        }
    }

    for (const QJsonValue& fv : frames) {
        const QJsonObject f = fv.toObject();
        const QRectF r = mmRect(f.value(QStringLiteral("rect")));
        const qint64 slot = static_cast<qint64>(num(f, "slot"));
        const bool hovered = r.contains(hover);
        const bool dropTarget = m_dropActive && str(f, "kind") == QStringLiteral("image") && r.contains(m_dropPos);
        if (slot == selected) {
            continue; // drawn with its handles below
        }
        if (str(f, "kind") == QStringLiteral("image")) {
            if (dropTarget) {
                p.fillRect(r, withAlpha(m_palette.color(QPalette::Highlight), 0.18));
                p.setPen(QPen(m_palette.color(QPalette::Highlight), 2.5));
                p.setBrush(Qt::NoBrush);
                p.drawRect(r.adjusted(1.25, 1.25, -1.25, -1.25));
            } else if (guides || flag(f, "empty") || hovered) {
                dashedRect(p, r.adjusted(0.7, 0.7, -0.7, -0.7), hovered ? kSelection : kFrameGuide, 1.4);
                if (flag(f, "empty")) {
                    p.setPen(hovered ? kSelection : kFrameGuide);
                    crispText(p, dpr, r, Qt::AlignCenter,
                              QStringLiteral("🖼 + #%1").arg(f.value(QStringLiteral("index")).toInt()), uiTextPx());
                }
            }
        } else {
            if (guides || hovered) {
                const QColor c = hovered ? kTextFrame : withAlpha(kTextFrame, 0.7);
                dashedRect(p, r, c, 1.2, 3.0, 3.0);
                const QRectF badge(r.left(), std::max(m_paper.top() - 15.0, r.top() - 15.0), 16, 14);
                p.setPen(Qt::NoPen);
                p.setBrush(c);
                p.drawRoundedRect(badge, 2, 2);
                p.setPen(Qt::white);
                crispText(p, dpr, badge, Qt::AlignCenter, QStringLiteral("T"), 10.0);
            }
            if (flag(f, "empty") && !flag(f, "editing")) {
                const QString a = str(f, "align");
                const Qt::Alignment al = a == QStringLiteral("Center")  ? Qt::AlignHCenter
                                         : a == QStringLiteral("Right") ? Qt::AlignRight
                                                                        : Qt::AlignLeft;
                p.setPen(withAlpha(kTextFrame, 0.75));
                crispText(p, dpr, r, al | Qt::AlignTop, T("Click to edit text…"), uiTextPx());
            }
        }
    }

    // Caret and text selection of the edited frame.
    const QJsonObject caret = obj(m_overlay, "caret");
    if (!caret.isEmpty()) {
        for (const QJsonValue& sv : arr(caret, "selection")) {
            p.fillRect(mmRect(sv), withAlpha(m_palette.color(QPalette::Highlight), 0.35));
        }
        const QRectF c = mmRect(caret.value(QStringLiteral("caret")));
        const QColor ink = colorFromJsonValue(caret.value(QStringLiteral("color")));
        p.fillRect(QRectF(c.left() - 0.75, c.top(), 1.5, std::max(4.0, c.height())), ink);
    }

    // The selected frame with its handles and the move handle.
    if (!selection.isEmpty()) {
        const QRectF r = mmRect(selection.value(QStringLiteral("rect")));
        p.setPen(QPen(kSelection, 1.5));
        p.setBrush(Qt::NoBrush);
        p.drawRect(r);
        lumaprint::canvas::paintHandles(p, r, hover, kSelection, kHandleRadius);
        lumaprint::canvas::paintMoveHandle(p, dpr, mmRect(selection.value(QStringLiteral("move_handle"))), hover,
                                           kSelection);
    }

    // Preview of a frame being drawn, moved or resized.
    const QJsonObject preview = obj(m_overlay, "preview");
    if (!preview.isEmpty()) {
        const QString kind = str(preview, "kind");
        const QColor c = kind == QStringLiteral("text")     ? kTextFrame
                         : kind == QStringLiteral("create") ? kSuccess
                                                            : kSelection;
        const QRectF r = mmRect(preview.value(QStringLiteral("rect")));
        p.fillRect(r, withAlpha(c, 0.18));
        p.setPen(QPen(c, 2.0));
        p.setBrush(Qt::NoBrush);
        p.drawRect(r);
        crispText(p, dpr, r, Qt::AlignCenter, str(preview, "label"), uiTextPx());
    }
}

// ------------------------------------------------------------------------------- pointer

QJsonObject CanvasWindow::pointerArgs(const QPointF& pos, Qt::KeyboardModifiers mods) const {
    const QPointF mm = toMm(pos);
    return QJsonObject{{K("x"), mm.x()},
                       {K("y"), mm.y()},
                       {K("mm_per_px"), mmPerPx()},
                       {K("shift"), bool(mods & Qt::ShiftModifier)},
                       {K("alt"), bool(mods & Qt::AltModifier)},
                       {K("ctrl"), bool(mods & Qt::ControlModifier)}};
}

void CanvasWindow::mousePressEvent(QMouseEvent* event) {
    const QPointF pos = event->position();
    if (closeNoticeAt(pos)) {
        return;
    }
    m_pressPos = pos;
    m_lastPos = pos;
    m_dragStarted = false;
    m_internalDrag = false;
    m_press = Press::None;
    if (event->button() == Qt::MiddleButton) {
        m_press = Press::Pan;
        applyCursor(QStringLiteral("grabbing"));
        return;
    }
    if (event->button() == Qt::RightButton) {
        if (spreadMode()) {
            const QJsonValue ctx = m_bridge->op("canvas.context", pointerArgs(pos, event->modifiers()));
            emit contextMenuRequested(ctx, event->globalPosition().toPoint());
        }
        return;
    }
    if (event->button() == Qt::LeftButton) {
        m_press = Press::Canvas;
    }
}

void CanvasWindow::mouseMoveEvent(QMouseEvent* event) {
    const QPointF pos = event->position();
    const QPointF delta = pos - m_lastPos;
    m_lastPos = pos;
    m_hoverPos = pos;
    if (m_press == Press::Pan) {
        panBy(delta);
        return;
    }
    if (m_press == Press::Canvas && spreadMode()) {
        if (!m_dragStarted &&
            (pos - m_pressPos).manhattanLength() >= QGuiApplication::styleHints()->startDragDistance()) {
            m_dragStarted = true;
            const QJsonObject r =
                m_bridge->op("canvas.drag_start", pointerArgs(m_pressPos, event->modifiers())).toObject();
            const QString kind = str(r, "kind");
            if (kind == QStringLiteral("internal")) {
                m_internalDrag = true;
                applyCursor(str(r, "cursor"));
            } else if (kind == QStringLiteral("dnd")) {
                m_press = Press::None;
                emit dragRequested(obj(r, "payload"));
                return;
            }
        }
        if (m_internalDrag) {
            m_bridge->opQuiet("canvas.drag_move", pointerArgs(pos, event->modifiers()));
            refreshOverlay();
            const QString key = m_bridge->query("render_key").toString();
            if (key != m_renderKey) {
                m_renderKey = key; // the photo moved inside its frame
                schedulePreview();
            }
            update();
        }
        return;
    }
    if (event->buttons() == Qt::NoButton) {
        if (spreadMode() && m_paper.adjusted(-30, -30, 30, 30).contains(pos)) {
            const QJsonObject r = m_bridge->opQuiet("canvas.hover", pointerArgs(pos, event->modifiers())).toObject();
            applyCursor(str(r, "cursor"));
        } else {
            applyCursor(QString());
        }
        update(); // hover state of frames and handles
    }
}

void CanvasWindow::mouseReleaseEvent(QMouseEvent* event) {
    const Press press = m_press;
    m_press = Press::None;
    if (press == Press::Pan) {
        applyCursor(QString());
        return;
    }
    if (press != Press::Canvas || !spreadMode()) {
        return;
    }
    if (m_internalDrag) {
        m_internalDrag = false;
        m_bridge->op("canvas.drag_end");
        applyCursor(QString());
        return;
    }
    if (!m_dragStarted) {
        m_bridge->op("canvas.click", pointerArgs(m_pressPos, event->modifiers()));
    }
}

void CanvasWindow::mouseDoubleClickEvent(QMouseEvent* event) {
    if (event->button() == Qt::LeftButton && spreadMode()) {
        m_bridge->op("canvas.double_click", pointerArgs(event->position(), event->modifiers()));
    }
}

void CanvasWindow::wheelEvent(QWheelEvent* event) {
    const QPointF pos = event->position();
    const Qt::KeyboardModifiers mods = event->modifiers();
    const QPoint angle = event->angleDelta();
    const QPoint pixels = event->pixelDelta();
    if (mods & Qt::ControlModifier) {
        const double steps = angle.y() / 120.0;
        if (std::abs(steps) >= 0.01) {
            setRealFactorAt(realFactor() * std::pow(kWheelStep, steps), pos);
        }
        event->accept();
        return;
    }
    if ((mods & Qt::ShiftModifier) && spreadMode()) {
        // Shift + wheel zooms the photo in the frame under the pointer, one step per notch;
        // small touchpad deltas are collected until they add up to a notch.
        const int notches = takeFrameWheelNotches(event);
        for (int i = 0; i < std::abs(notches); ++i) {
            QJsonObject args = pointerArgs(pos, mods);
            args.insert(K("steps"), notches > 0 ? 1.0 : -1.0);
            m_bridge->op("canvas.wheel", args);
        }
        event->accept();
        return;
    }
    const QPointF scroll = !pixels.isNull() ? QPointF(pixels) : QPointF(angle) / 120.0 * 40.0;
    panBy(scroll);
    event->accept();
}

// ------------------------------------------------------------------------------- keys

bool CanvasWindow::handleTextKey(QKeyEvent* event) {
    const Qt::KeyboardModifiers mods = event->modifiers();
    const bool ctrl = mods & Qt::ControlModifier;
    const bool shift = mods & Qt::ShiftModifier;
    auto key = [this, ctrl, shift](const char* name) {
        m_bridge->op("text.key", QJsonObject{{K("key"), K(name)}, {K("word"), ctrl}, {K("select"), shift}});
        return true;
    };
    switch (event->key()) {
    case Qt::Key_Left:
        return key("Left");
    case Qt::Key_Right:
        return key("Right");
    case Qt::Key_Up:
        return key("Up");
    case Qt::Key_Down:
        return key("Down");
    case Qt::Key_Home:
        return key("Home");
    case Qt::Key_End:
        return key("End");
    case Qt::Key_Backspace:
        return key("Backspace");
    case Qt::Key_Delete:
        return key("Delete");
    case Qt::Key_Return:
    case Qt::Key_Enter:
        return key("Enter");
    case Qt::Key_Escape:
        return key("Escape");
    default:
        break;
    }
    if (ctrl) {
        QClipboard* clip = QGuiApplication::clipboard();
        if (event->key() == Qt::Key_A) {
            return key("SelectAll");
        }
        if (event->key() == Qt::Key_C) {
            const QJsonValue t = m_bridge->opQuiet("text.copy");
            if (t.isString()) {
                clip->setText(t.toString());
            }
            return true;
        }
        if (event->key() == Qt::Key_X) {
            const QJsonValue t = m_bridge->op("text.cut");
            if (t.isString()) {
                clip->setText(t.toString());
            }
            return true;
        }
        if (event->key() == Qt::Key_V) {
            m_bridge->op("text.paste", QJsonObject{{K("text"), clip->text()}});
            return true;
        }
        return false;
    }
    const QString text = event->text();
    if (!text.isEmpty() && text.at(0).isPrint() && !(mods & Qt::AltModifier)) {
        m_bridge->op("text.input", QJsonObject{{K("text"), text}});
        return true;
    }
    return false;
}

void CanvasWindow::keyPressEvent(QKeyEvent* event) {
    if (spreadMode() && editingText() && handleTextKey(event)) {
        event->accept();
        return;
    }
    // Typing into a selected empty image frame makes it a text frame.
    const QString text = event->text();
    if (spreadMode() && !(event->modifiers() & (Qt::ControlModifier | Qt::AltModifier)) && !text.isEmpty() &&
        text.at(0).isPrint() && !text.trimmed().isEmpty() &&
        m_bridge->op("text.input", QJsonObject{{K("text"), text}}).toBool()) {
        event->accept();
        return;
    }
    emit keyForwarded(event);
}

// ------------------------------------------------------------------------------- drag and drop

bool CanvasWindow::handleDragEvent(QEvent* ev, bool forward) {
    if (ev->type() == QEvent::DragLeave) {
        m_dropActive = false;
        update();
        if (forward) {
            forwardDrag(ev);
        }
        return forward;
    }
    auto* de = static_cast<QDropEvent*>(ev);
    const QPointF pos = de->position();
    const QJsonObject payload = lumaprint::payloadFromMime(de->mimeData());
    const QStringList files = lumaprint::localPathsFromMime(de->mimeData());
    const bool photo = payload.contains(K("PoolImage")) || payload.contains(K("SlotImage"));
    if (!photo && files.isEmpty()) {
        if (forward) {
            return forwardDrag(ev);
        }
        ev->ignore();
        return false;
    }
    const QPointF mm = toMm(pos);
    const QJsonValue frame =
        spreadMode() ? m_bridge->opQuiet("canvas.frame_at", QJsonObject{{K("x"), mm.x()}, {K("y"), mm.y()}})
                     : QJsonValue();
    const bool accept = frame.isDouble() || !files.isEmpty();
    if (ev->type() != QEvent::Drop) {
        m_dropActive = accept;
        m_dropPos = pos;
        update();
        if (accept) {
            de->acceptProposedAction();
        } else {
            de->ignore();
        }
        return true;
    }
    m_dropActive = false;
    update();
    if (!accept) {
        de->ignore();
        return true;
    }
    de->acceptProposedAction();
    if (!files.isEmpty()) {
        emit filesDropped(files, frame.isDouble() ? static_cast<qint64>(frame.toDouble()) : -1);
        return true;
    }
    const int spread = m_state.value(QStringLiteral("active_spread")).toInt();
    m_bridge->op("drop", QJsonObject{{K("payload"), payload},
                                     {K("target"), QJsonObject{{K("Frame"), QJsonObject{{K("spread"), spread},
                                                                                       {K("slot"), frame}}}}}});
    return true;
}

bool CanvasWindow::event(QEvent* ev) {
    if (ev->type() == QEvent::Leave) {
        m_hoverPos = QPointF(-1e6, -1e6);
        update();
    }
    return lumaprint::CanvasBase::event(ev);
}

QColor colorFromJsonValue(const QJsonValue& v) {
    const QJsonObject o = v.toObject();
    return QColor(o.value(QStringLiteral("r")).toInt(), o.value(QStringLiteral("g")).toInt(),
                  o.value(QStringLiteral("b")).toInt());
}

} // namespace lumazine
