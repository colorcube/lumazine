#include "PoolDock.h"

#include "common/Widgets.h"

#include <KColorScheme>

#include <QApplication>
#include <QCheckBox>
#include <QDrag>
#include <QDragEnterEvent>
#include <QHBoxLayout>
#include <QLabel>
#include <QMenu>
#include <QMimeData>
#include <QMouseEvent>
#include <QPainter>
#include <QPushButton>
#include <QStyle>
#include <QVBoxLayout>

#include <cmath>

namespace lumazine {

namespace {


// The pool rows use the shared roles; the spread cards add theirs behind them.
const int kIdRole = lumaprint::PoolIdRole;
const int kImageRole = lumaprint::PoolImageRole;
const int kImageCardRole = lumaprint::SheetImageRole;
const int kActiveRole = lumaprint::SheetActiveRole;
/// Drag payload of a spread card being moved (only this list takes it).
const char* const kMoveSpread = "MoveSpread";

bool isPhotoPayload(const QJsonObject& payload) {
    return payload.contains(QStringLiteral("PoolImage")) || payload.contains(QStringLiteral("SlotImage"));
}

} // namespace

// ------------------------------------------------------------------------------- PoolList

PoolList::PoolList(Bridge* bridge, QWidget* parent) : QListWidget(parent), m_bridge(bridge) {
    enableDragAndDrop();
    setSelectionMode(QAbstractItemView::SingleSelection);
}

void PoolList::enableDragAndDrop() {
    // setViewMode() and setMovement() switch dragging off again: runs after each of them.
    setDragEnabled(true);
    setAcceptDrops(true);
    viewport()->setAcceptDrops(true);
    setDropIndicatorShown(false);
    setDragDropMode(QAbstractItemView::DragDrop);
    setDefaultDropAction(Qt::CopyAction);
}

void PoolList::resizeEvent(QResizeEvent* event) {
    QListWidget::resizeEvent(event);
    emit resized();
}

QStringList PoolList::mimeTypes() const {
    return {lumaprint::payloadMimeType(), QStringLiteral("text/uri-list")};
}

QMimeData* PoolList::mimeData(const QList<QListWidgetItem*>& items) const {
    if (items.isEmpty()) {
        return nullptr;
    }
    return lumaprint::payloadMimeData(QJsonObject{{K("PoolImage"), items.first()->data(kIdRole).toLongLong()}});
}

void PoolList::startDrag(Qt::DropActions) {
    QListWidgetItem* item = currentItem();
    if (!item) {
        return;
    }
    m_bridge->op("pool.select", QJsonObject{{K("id"), item->data(kIdRole).toLongLong()}});
    auto* drag = new QDrag(this);
    drag->setMimeData(mimeData({item}));
    const QImage thumb = item->data(kImageRole).value<QImage>();
    if (!thumb.isNull()) {
        drag->setPixmap(QPixmap::fromImage(thumb.scaled(72, 72, Qt::KeepAspectRatio, Qt::SmoothTransformation)));
    }
    drag->exec(Qt::CopyAction | Qt::MoveAction, Qt::CopyAction);
}

void PoolList::dragEnterEvent(QDragEnterEvent* event) {
    if (lumaprint::payloadFromMime(event->mimeData()).contains(K("SlotImage")) ||
        !lumaprint::localPathsFromMime(event->mimeData()).isEmpty()) {
        event->acceptProposedAction();
        return;
    }
    event->ignore();
}

void PoolList::dragMoveEvent(QDragMoveEvent* event) {
    if (lumaprint::payloadFromMime(event->mimeData()).contains(K("SlotImage")) ||
        !lumaprint::localPathsFromMime(event->mimeData()).isEmpty()) {
        event->acceptProposedAction();
        return;
    }
    event->ignore();
}

void PoolList::dropEvent(QDropEvent* event) {
    const QJsonObject payload = lumaprint::payloadFromMime(event->mimeData());
    if (payload.contains(K("SlotImage"))) {
        // A placed photo dragged back into the pool leaves its frame.
        m_bridge->op("drop", QJsonObject{{K("payload"), payload}, {K("target"), K("Pool")}});
        event->acceptProposedAction();
        return;
    }
    const QStringList paths = lumaprint::localPathsFromMime(event->mimeData());
    if (!paths.isEmpty()) {
        event->acceptProposedAction();
        emit filesDropped(paths);
    }
}

// ------------------------------------------------------------------------------- PoolDock

PoolDock::PoolDock(Bridge* bridge, QWidget* parent)
    : QWidget(parent), m_bridge(bridge), m_list(new PoolList(bridge, this)),
      m_delegate(new lumaprint::PoolItemDelegate(m_list)), m_unusedOnly(new QCheckBox(T("Show unplaced only"), this)),
      m_distribute(new QPushButton(QIcon::fromTheme(QStringLiteral("distribute-randomize")),
                                   T("Distribute onto sheets"), this)),
      m_empty(new QLabel(T("Drag images here or click 'Add'."), this)) {
    auto* add = new QPushButton(QIcon::fromTheme(QStringLiteral("list-add")), T("Add"), this);
    add->setToolTip(T("Choose images to add to the image pool (or drag and drop them here)"));
    m_distribute->setToolTip(T("Automatically distributes unplaced pool images onto free slots"));
    auto* buttons = new QHBoxLayout();
    buttons->addWidget(add);
    buttons->addWidget(m_distribute);
    buttons->addStretch(1);

    m_list->setItemDelegate(m_delegate);
    m_list->setToolTip(T("Drag onto a page or image slot (double-click to place, right-click for actions)"));
    m_list->setContextMenuPolicy(Qt::CustomContextMenu);
    m_empty->setWordWrap(true);
    m_empty->setAlignment(Qt::AlignCenter);
    m_empty->setEnabled(false);

    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(4, 4, 4, 4);
    layout->addLayout(buttons);
    layout->addWidget(m_unusedOnly);
    layout->addWidget(m_empty);
    layout->addWidget(m_list, 1);

    connect(add, &QPushButton::clicked, this, &PoolDock::addRequested);
    connect(m_distribute, &QPushButton::clicked, this, [this] { m_bridge->op("distribute"); });
    connect(m_unusedOnly, &QCheckBox::toggled, this,
            [this](bool on) { m_bridge->op("pool.unused_only", QJsonObject{{K("on"), on}}); });
    connect(m_list, &QListWidget::itemClicked, this, [this](QListWidgetItem* item) {
        m_bridge->op("pool.select", QJsonObject{{K("id"), item->data(kIdRole).toLongLong()}});
    });
    connect(m_list, &QListWidget::itemDoubleClicked, this, [this](QListWidgetItem* item) {
        m_bridge->op("pool.place", QJsonObject{{K("id"), item->data(kIdRole).toLongLong()}});
    });
    connect(m_list, &QWidget::customContextMenuRequested, this, &PoolDock::showContextMenu);
    connect(m_list, &PoolList::filesDropped, this, &PoolDock::filesDropped);
    connect(m_list, &PoolList::resized, this,
            [this] { lumaprint::layoutPoolList(m_list, m_delegate, m_horizontal); });
    connect(m_bridge, &Bridge::changed, this, &PoolDock::refresh);
    refresh();
}

void PoolDock::setHorizontal(bool horizontal) {
    m_horizontal = horizontal;
    lumaprint::setPoolListOrientation(m_list, horizontal);
    m_list->enableDragAndDrop();
    lumaprint::layoutPoolList(m_list, m_delegate, horizontal);
    refresh();
}

void PoolDock::refresh() {
    const QJsonObject pool = m_bridge->queryObject("pool");
    const bool unusedOnly = flag(pool, "unused_only");
    const QJsonArray items = arr(pool, "items");
    {
        const QSignalBlocker block(m_unusedOnly);
        m_unusedOnly->setChecked(unusedOnly);
    }
    m_distribute->setEnabled(!items.isEmpty());
    m_empty->setVisible(items.isEmpty());

    QVector<QJsonObject> entries;
    QHash<qint64, QImage> thumbs;
    for (const QJsonValue& v : items) {
        const QJsonObject img = v.toObject();
        const qint64 id = img.value(QStringLiteral("id")).toInteger();
        QImage thumb = m_thumbs.value(id);
        if (thumb.isNull()) {
            thumb = m_bridge->poolThumbnail(static_cast<quint64>(id), lumaprint::kPoolThumbPx, lumaprint::kPoolThumbPx).copy();
        }
        thumbs.insert(id, thumb);
        if (unusedOnly && img.value(QStringLiteral("uses")).toInt() > 0) {
            continue;
        }
        entries.append(img);
    }
    m_thumbs = thumbs;

    // Items are updated in place while the photos stay the same: rebuilding the list on every
    // change would cancel a running double-click or drag.
    bool sameIds = m_list->count() == entries.size();
    for (int row = 0; sameIds && row < entries.size(); ++row) {
        sameIds = m_list->item(row)->data(kIdRole).toLongLong() == entries.at(row).value(QStringLiteral("id")).toInteger();
    }
    const QSignalBlocker block(m_list);
    if (!sameIds) {
        m_list->clear();
        for (const QJsonObject& e : std::as_const(entries)) {
            auto* item = new QListWidgetItem(m_list);
            item->setData(kIdRole, e.value(QStringLiteral("id")).toInteger());
        }
    }
    QListWidgetItem* current = nullptr;
    for (int row = 0; row < entries.size(); ++row) {
        const QJsonObject& e = entries.at(row);
        const qint64 id = e.value(QStringLiteral("id")).toInteger();
        QListWidgetItem* item = m_list->item(row);
        lumaprint::setPoolItem(item, {id, str(e, "name"), str(e, "detail"), e.value(QStringLiteral("uses")).toInt(),
                                      str(e, "pages"), m_thumbs.value(id), row + 1 == entries.size()});
        if (flag(e, "selected")) {
            current = item;
        }
    }
    if (current) {
        if (m_list->currentItem() != current) {
            m_list->setCurrentItem(current);
        }
        current->setSelected(true);
    } else {
        m_list->clearSelection();
    }
}

void PoolDock::showContextMenu(const QPoint& pos) {
    QListWidgetItem* item = m_list->itemAt(pos);
    QMenu menu(this);
    if (!item) {
        menu.addAction(QIcon::fromTheme(QStringLiteral("list-add")), T("Add"), this, &PoolDock::addRequested);
        menu.exec(m_list->viewport()->mapToGlobal(pos));
        return;
    }
    const qint64 id = item->data(kIdRole).toLongLong();
    m_bridge->op("pool.select", QJsonObject{{K("id"), id}});
    auto transform = [this, id](int turns, bool h, bool v) {
        m_bridge->op("pool.transform",
                     QJsonObject{{K("id"), id}, {K("turns"), turns}, {K("flip_h"), h}, {K("flip_v"), v}});
    };
    menu.addAction(QIcon::fromTheme(QStringLiteral("insert-image")), T("Put on active spread / slot"), this,
                   [this, id] { m_bridge->op("pool.place", QJsonObject{{K("id"), id}}); });
    menu.addSeparator();
    menu.addAction(QIcon::fromTheme(QStringLiteral("object-rotate-right")), T("Rotate 90° right"), this,
                   [transform] { transform(1, false, false); });
    menu.addAction(QIcon::fromTheme(QStringLiteral("object-rotate-left")), T("Rotate 90° left"), this,
                   [transform] { transform(3, false, false); });
    menu.addAction(QIcon::fromTheme(QStringLiteral("object-flip-horizontal")), T("Flip horizontally"), this,
                   [transform] { transform(0, true, false); });
    menu.addAction(QIcon::fromTheme(QStringLiteral("object-flip-vertical")), T("Flip vertically"), this,
                   [transform] { transform(0, false, true); });
    menu.addSeparator();
    menu.addAction(QIcon::fromTheme(QStringLiteral("edit-delete")), T("Remove from image pool"), this,
                   [this, id] { m_bridge->op("pool.remove", QJsonObject{{K("id"), id}}); });
    menu.exec(m_list->viewport()->mapToGlobal(pos));
}

// ------------------------------------------------------------------------------- SpreadList

SpreadList::SpreadList(Bridge* bridge, QWidget* parent)
    : QListWidget(parent), m_bridge(bridge), m_delegate(new lumaprint::SheetCardDelegate(this)) {
    setItemDelegate(m_delegate);
    setSelectionMode(QAbstractItemView::SingleSelection);
    enableDragAndDrop();
}

void SpreadList::resizeEvent(QResizeEvent* event) {
    QListWidget::resizeEvent(event);
    emit resized();
}

void SpreadList::enableDragAndDrop() {
    setDragEnabled(false); // drags start in mouseMoveEvent (from a frame of a card)
    setAcceptDrops(true);
    viewport()->setAcceptDrops(true);
    setDropIndicatorShown(false);
    setDragDropMode(QAbstractItemView::DropOnly);
}

QStringList SpreadList::mimeTypes() const {
    return {lumaprint::payloadMimeType(), QStringLiteral("text/uri-list")};
}

std::pair<int, qint64> SpreadList::hit(const QPoint& pos, bool filledOnly) const {
    QListWidgetItem* item = itemAt(pos);
    if (!item) {
        return {-1, -1};
    }
    const int index = item->data(kIdRole).toInt();
    const QRectF card = m_delegate->cardRect(visualItemRect(item));
    const QImage image = item->data(kImageCardRole).value<QImage>();
    const QSize cardSize = m_delegate->cardSize();
    const QRectF thumb = m_delegate->thumbRect(
        card, image.isNull() ? QSizeF(cardSize.width(), cardSize.height()) : QSizeF(image.size()));
    if (index >= 0 && index < m_cards.size() && thumb.contains(pos)) {
        const QPointF f((pos.x() - thumb.left()) / thumb.width(), (pos.y() - thumb.top()) / thumb.height());
        for (const QJsonValue& sv : arr(m_cards.at(index).toObject(), "slots")) {
            const QJsonObject s = sv.toObject();
            // A photo is grabbed on its visible part, a drop lands anywhere in the frame.
            const QJsonArray r = arr(s, filledOnly ? "photo" : "rect");
            if (r.size() == 4 && (!filledOnly || flag(s, "filled")) &&
                QRectF(r.at(0).toDouble(), r.at(1).toDouble(), r.at(2).toDouble(), r.at(3).toDouble()).contains(f)) {
                return {index, s.value(QStringLiteral("slot")).toInteger()};
            }
        }
    }
    return {index, -1};
}

qint64 SpreadList::slotAsset(int spread, qint64 slot) const {
    if (spread < 0 || spread >= m_cards.size()) {
        return -1;
    }
    for (const QJsonValue& sv : arr(m_cards.at(spread).toObject(), "slots")) {
        const QJsonObject s = sv.toObject();
        if (s.value(QStringLiteral("slot")).toInteger() == slot && s.value(QStringLiteral("asset")).isDouble()) {
            return s.value(QStringLiteral("asset")).toInteger();
        }
    }
    return -1;
}

void SpreadList::mousePressEvent(QMouseEvent* event) {
    m_pressPos = event->position().toPoint();
    m_pressHit = event->button() == Qt::LeftButton ? hit(m_pressPos, true) : std::pair<int, qint64>{-1, -1};
    // Not on a placed photo: the card itself can be dragged (not the cover).
    m_pressOnCard = m_pressHit.first > 0 && m_pressHit.second < 0;
    QListWidget::mousePressEvent(event);
}

void SpreadList::mouseMoveEvent(QMouseEvent* event) {
    if ((event->buttons() & Qt::LeftButton) && m_pressHit.second >= 0 &&
        (event->position().toPoint() - m_pressPos).manhattanLength() >= QApplication::startDragDistance()) {
        const QJsonObject payload{
            {K("SlotImage"), QJsonObject{{K("spread"), m_pressHit.first}, {K("slot"), m_pressHit.second}}}};
        const qint64 asset = slotAsset(m_pressHit.first, m_pressHit.second);
        m_pressHit = {-1, -1};
        auto* drag = new QDrag(this);
        drag->setMimeData(lumaprint::payloadMimeData(payload));
        // The photo goes with the pointer, as when dragging it from the pool.
        if (asset >= 0) {
            const QImage thumb = m_bridge->poolThumbnail(static_cast<quint64>(asset), 96, 96);
            if (!thumb.isNull()) {
                drag->setPixmap(QPixmap::fromImage(thumb.copy()));
            }
        }
        drag->exec(Qt::MoveAction | Qt::CopyAction, Qt::MoveAction);
        return;
    }
    if ((event->buttons() & Qt::LeftButton) && m_pressOnCard &&
        (event->position().toPoint() - m_pressPos).manhattanLength() >= QApplication::startDragDistance()) {
        const int spread = m_pressHit.first;
        m_pressOnCard = false;
        m_pressHit = {-1, -1};
        auto* drag = new QDrag(this);
        drag->setMimeData(lumaprint::payloadMimeData(QJsonObject{{K(kMoveSpread), spread}}));
        if (QListWidgetItem* it = item(spread)) {
            const QImage thumb = it->data(kImageCardRole).value<QImage>();
            if (!thumb.isNull()) {
                drag->setPixmap(QPixmap::fromImage(thumb.scaled(96, 96, Qt::KeepAspectRatio, Qt::SmoothTransformation)));
            }
        }
        drag->exec(Qt::MoveAction, Qt::MoveAction);
        return;
    }
    QListWidget::mouseMoveEvent(event);
}

void SpreadList::dragEnterEvent(QDragEnterEvent* event) {
    const QJsonObject payload = lumaprint::payloadFromMime(event->mimeData());
    if (isPhotoPayload(payload) || payload.contains(K(kMoveSpread)) ||
        !lumaprint::localPathsFromMime(event->mimeData()).isEmpty()) {
        event->acceptProposedAction();
        return;
    }
    event->ignore();
}

void SpreadList::dragMoveEvent(QDragMoveEvent* event) {
    // A moved spread goes anywhere but onto the cover.
    const int minIndex = lumaprint::payloadFromMime(event->mimeData()).contains(K(kMoveSpread)) ? 1 : 0;
    if (hit(event->position().toPoint(), false).first >= minIndex) {
        event->acceptProposedAction();
        return;
    }
    event->ignore();
}

void SpreadList::dropEvent(QDropEvent* event) {
    const auto [spread, slot] = hit(event->position().toPoint(), false);
    if (spread < 0) {
        event->ignore();
        return;
    }
    const QJsonObject payload = lumaprint::payloadFromMime(event->mimeData());
    if (payload.contains(K(kMoveSpread))) {
        const int from = payload.value(K(kMoveSpread)).toInt();
        if (spread < 1) {
            event->ignore();
            return;
        }
        event->acceptProposedAction();
        m_bridge->op("move_spread", QJsonObject{{K("from"), from}, {K("to"), spread}});
        return;
    }
    event->acceptProposedAction();
    const QStringList paths = lumaprint::localPathsFromMime(event->mimeData());
    if (!paths.isEmpty()) {
        emit filesDropped(paths, spread, slot);
        return;
    }
    const QJsonValue target = slot >= 0 ? QJsonValue(QJsonObject{{K("Frame"), QJsonObject{{K("spread"), spread},
                                                                                         {K("slot"), slot}}}})
                                        : QJsonValue(QJsonObject{{K("Spread"), spread}});
    m_bridge->op("drop", QJsonObject{{K("payload"), payload}, {K("target"), target}});
}

// ------------------------------------------------------------------------------- SpreadsDock

SpreadsDock::SpreadsDock(Bridge* bridge, QWidget* parent)
    : QWidget(parent), m_bridge(bridge), m_label(new QLabel(this)),
      m_add(new QPushButton(T("+4 pages"), this)), m_remove(new QPushButton(T("-4 pages"), this)),
      m_list(new SpreadList(bridge, this)) {
    m_add->setToolTip(T("Add 4 pages (one sheet)"));
    m_remove->setToolTip(T("Remove the last 4 pages"));
    m_label->setEnabled(false);
    auto* row = new QHBoxLayout();
    row->addWidget(m_label);
    row->addStretch(1);
    row->addWidget(m_add);
    row->addWidget(m_remove);
    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(4, 4, 4, 4);
    layout->addLayout(row);
    layout->addWidget(m_list, 1);
    m_list->setContextMenuPolicy(Qt::CustomContextMenu);
    m_list->setToolTip(T("Drop a photo on a frame of a spread; drag a placed photo onto another frame to swap; drag a spread onto another to move it"));
    m_list->enableDragAndDrop();

    connect(m_add, &QPushButton::clicked, this, [this] { m_bridge->op("add_pages"); });
    connect(m_remove, &QPushButton::clicked, this, [this] { m_bridge->op("remove_pages"); });
    connect(m_list, &QListWidget::itemClicked, this, [this](QListWidgetItem* item) {
        m_bridge->op("select_spread", QJsonObject{{K("index"), item->data(kIdRole).toInt()}});
    });
    connect(m_list, &QWidget::customContextMenuRequested, this, &SpreadsDock::showContextMenu);
    connect(m_list, &SpreadList::filesDropped, this, &SpreadsDock::filesDropped);
    connect(m_list, &SpreadList::resized, this, &SpreadsDock::updateCardSize);
    connect(m_bridge, &Bridge::changed, this, &SpreadsDock::refresh);
    m_thumbTimer.setSingleShot(true);
    m_thumbTimer.setInterval(120);
    connect(&m_thumbTimer, &QTimer::timeout, this, &SpreadsDock::renderThumbs);
    setHorizontal(false);
}

void SpreadsDock::setHorizontal(bool horizontal) {
    m_horizontal = horizontal;
    lumaprint::setSheetListOrientation(m_list, horizontal);
    m_list->enableDragAndDrop();
    updateCardSize();
    refresh();
}

void SpreadsDock::updateCardSize() {
    if (!lumaprint::layoutSheetList(m_list, m_list->cardDelegate(), m_horizontal, m_aspect)) {
        return;
    }
    // Sharper thumbnails once the cards grew past the rendered ones.
    const QSize card = m_list->cardDelegate()->cardSize();
    const int needed = static_cast<int>(std::lround(std::max(card.width(), card.height()) * devicePixelRatioF()));
    if (needed > m_thumbSourcePx) {
        m_thumbTimer.start();
    }
}

void SpreadsDock::refresh() {
    const QJsonObject vm = m_bridge->queryObject("spreads");
    m_label->setText(str(vm, "label"));
    m_remove->setEnabled(flag(vm, "can_remove"));
    const double aspect = std::clamp(num(vm, "aspect", 1.4), 0.3, 4.0);
    if (std::abs(aspect - m_aspect) > 1e-3) {
        m_aspect = aspect;
        m_thumbSourcePx = 0;
        updateCardSize();
    }
    const QJsonArray cards = arr(vm, "cards");
    m_list->setCards(cards);
    const QSignalBlocker block(m_list);
    if (m_list->count() != cards.size()) {
        m_list->clear();
        for (int i = 0; i < cards.size(); ++i) {
            auto* item = new QListWidgetItem(m_list);
            item->setData(kIdRole, i);
        }
        m_thumbGeneration = 0;
    }
    QListWidgetItem* active = nullptr;
    for (int i = 0; i < cards.size(); ++i) {
        const QJsonObject c = cards.at(i).toObject();
        QListWidgetItem* item = m_list->item(i);
        if (item->text() != str(c, "caption")) {
            item->setText(str(c, "caption"));
        }
        if (!item->data(lumaprint::SheetFoldRole).toBool()) {
            item->setData(lumaprint::SheetFoldRole, true);
        }
        if (item->data(kActiveRole).toBool() != flag(c, "active")) {
            item->setData(kActiveRole, flag(c, "active"));
        }
        if (flag(c, "active")) {
            active = item;
        }
    }
    if (active) {
        m_list->setCurrentItem(active);
        active->setSelected(true);
    } else {
        m_list->clearSelection();
    }
    if (m_bridge->generation() != m_thumbGeneration) {
        m_thumbTimer.start();
    }
}

void SpreadsDock::renderThumbs() {
    m_thumbGeneration = m_bridge->generation();
    const QSize card = m_list->cardDelegate()->cardSize();
    // Rendered for the card's long side; drawn scaled into the card.
    const int longPx = static_cast<int>(std::lround(std::max(card.width(), card.height()) * devicePixelRatioF()));
    m_thumbSourcePx = longPx;
    for (int i = 0; i < m_list->count(); ++i) {
        const QImage img = m_bridge->spreadThumbnail(i, longPx);
        if (!img.isNull()) {
            m_list->item(i)->setData(kImageCardRole, img.copy());
        }
    }
}

void SpreadsDock::showContextMenu(const QPoint& pos) {
    QMenu menu(this);
    // On an inner spread: move it (the cover stays first).
    const QListWidgetItem* item = m_list->itemAt(pos);
    const int spread = item ? item->data(kIdRole).toInt() : -1;
    if (spread >= 1) {
        menu.addSection(item->text());
        QAction* left = menu.addAction(QIcon::fromTheme(QStringLiteral("go-previous")), T("Move left"), this, [this, spread] {
            m_bridge->op("move_spread", QJsonObject{{K("from"), spread}, {K("to"), spread - 1}});
        });
        left->setEnabled(spread > 1);
        QAction* right = menu.addAction(QIcon::fromTheme(QStringLiteral("go-next")), T("Move right"), this, [this, spread] {
            m_bridge->op("move_spread", QJsonObject{{K("from"), spread}, {K("to"), spread + 1}});
        });
        right->setEnabled(spread + 1 < m_list->count());
        menu.addSeparator();
    }
    menu.addAction(T("Add 4 pages (one sheet)"), this, [this] { m_bridge->op("add_pages"); });
    QAction* remove = menu.addAction(T("Remove the last 4 pages"), this, [this] { m_bridge->op("remove_pages"); });
    remove->setEnabled(m_remove->isEnabled());
    menu.addSeparator();
    menu.addAction(T("Distribute pool onto sheets"), this, [this] { m_bridge->op("distribute"); });
    menu.exec(m_list->viewport()->mapToGlobal(pos));
}

} // namespace lumazine
