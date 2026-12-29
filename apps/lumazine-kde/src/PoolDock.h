// The image pool (egui "Image pool" dock) and the sheet list (spread cards) of lumazine-kde.
#pragma once

#include "Bridge.h"

#include "common/PoolView.h"
#include "common/SheetCards.h"

#include <QHash>
#include <QIcon>
#include <QImage>
#include <QListWidget>
#include <QStyledItemDelegate>
#include <QTimer>

class QCheckBox;
class QLabel;
class QPushButton;
class QToolButton;

namespace lumazine {

/// The list of the pool with LumaZine drag payloads ({"PoolImage": id}); takes placed photos
/// back ({"SlotImage": …}) and files.
class PoolList : public QListWidget {
    Q_OBJECT
public:
    explicit PoolList(Bridge* bridge, QWidget* parent = nullptr);
    void enableDragAndDrop();

signals:
    void filesDropped(const QStringList& paths);
    void resized();

protected:
    void resizeEvent(QResizeEvent* event) override;
    QMimeData* mimeData(const QList<QListWidgetItem*>& items) const override;
    QStringList mimeTypes() const override;
    void dragEnterEvent(QDragEnterEvent* event) override;
    void dragMoveEvent(QDragMoveEvent* event) override;
    void dropEvent(QDropEvent* event) override;
    void startDrag(Qt::DropActions supportedActions) override;

private:
    Bridge* m_bridge;
};

class PoolDock : public QWidget {
    Q_OBJECT
public:
    explicit PoolDock(Bridge* bridge, QWidget* parent = nullptr);
    /// Icon grid when the dock sits at the top or bottom, list otherwise.
    void setHorizontal(bool horizontal);
    void refresh();

signals:
    void addRequested();
    void filesDropped(const QStringList& paths);

private:
    void showContextMenu(const QPoint& pos);

    Bridge* m_bridge;
    PoolList* m_list;
    lumaprint::PoolItemDelegate* m_delegate;
    QCheckBox* m_unusedOnly;
    QPushButton* m_distribute;
    QLabel* m_empty;
    QHash<qint64, QImage> m_thumbs;
    bool m_horizontal = false;
};

/// The spread cards: drop a photo on a frame of a thumbnail, drag a placed photo out of it,
/// drag a card (not the cover) onto another to move the spread there.
class SpreadList : public QListWidget {
    Q_OBJECT
public:
    explicit SpreadList(Bridge* bridge, QWidget* parent = nullptr);
    void setCards(const QJsonArray& cards) { m_cards = cards; }
    void enableDragAndDrop();
    lumaprint::SheetCardDelegate* cardDelegate() const { return m_delegate; }

signals:
    void filesDropped(const QStringList& paths, int spread, qint64 slot);
    void resized();

protected:
    void resizeEvent(QResizeEvent* event) override;
    QStringList mimeTypes() const override;
    void mousePressEvent(QMouseEvent* event) override;
    void mouseMoveEvent(QMouseEvent* event) override;
    void dragEnterEvent(QDragEnterEvent* event) override;
    void dragMoveEvent(QDragMoveEvent* event) override;
    void dropEvent(QDropEvent* event) override;

private:
    /// Spread and frame (or -1) under a viewport position.
    std::pair<int, qint64> hit(const QPoint& pos, bool filledOnly) const;
    /// The photo in frame `slot` of `spread` (-1: none).
    qint64 slotAsset(int spread, qint64 slot) const;
    Bridge* m_bridge;
    lumaprint::SheetCardDelegate* m_delegate;
    QJsonArray m_cards;
    QPoint m_pressPos;
    std::pair<int, qint64> m_pressHit{-1, -1};
    bool m_pressOnCard = false;
};

class SpreadsDock : public QWidget {
    Q_OBJECT
public:
    explicit SpreadsDock(Bridge* bridge, QWidget* parent = nullptr);
    void setHorizontal(bool horizontal);
    void refresh();

signals:
    void filesDropped(const QStringList& paths, int spread, qint64 slot);

private:
    void renderThumbs();
    void showContextMenu(const QPoint& pos);
    /// Card size from the list size: cards fill the width (side dock) or the height (bottom).
    void updateCardSize();

    Bridge* m_bridge;
    QLabel* m_label;
    QPushButton* m_add;
    QPushButton* m_remove;
    SpreadList* m_list;
    bool m_horizontal = false;
    QTimer m_thumbTimer;
    quint64 m_thumbGeneration = 0;
    int m_thumbSourcePx = 0; // long side of the rendered thumbnails
    double m_aspect = 1.4;
};

} // namespace lumazine
