#include "MainWindow.h"

#include "CalibrationDialog.h"
#include "CanvasWindow.h"
#include "Panels.h"
#include "PoolDock.h"
#include "TextFormat.h"
#include "common/ImageIcons.h"
#include "common/Widgets.h"
#include "common/WorkArea.h"

#include <KAboutApplicationDialog>
#include <KAboutData>
#include <KActionCollection>
#include <KActionMenu>
#include <KColorScheme>
#include <KColorSchemeManager>
#include <KColorSchemeMenu>
#include <KHelpMenu>
#include <KMessageBox>
#include <KSelectAction>
#include <KStandardAction>
#include <KToggleAction>
#include <KXMLGUIFactory>

#include <QActionGroup>
#include <QScopedValueRollback>
#include <QApplication>
#include <QCloseEvent>
#include <QComboBox>
#include <QDialog>
#include <QDialogButtonBox>
#include <QDockWidget>
#include <QDoubleSpinBox>
#include <QDrag>
#include <QDragEnterEvent>
#include <QFile>
#include <QFileDialog>
#include <QFileInfo>
#include <QHBoxLayout>
#include <QKeyEvent>
#include <QLabel>
#include <QMenu>
#include <QMimeData>
#include <QPainter>
#include <QPushButton>
#include <QScreen>
#include <QScrollArea>
#include <QStandardPaths>
#include <QStatusBar>
#include <QStyle>
#include <QTabWidget>
#include <QVBoxLayout>
#include <QWidgetAction>
#include <QWindow>
#include <QToolBar>
#include <QToolButton>

#include <algorithm>
#include <cmath>

namespace lumazine {

namespace {

constexpr double kNominalPxPerMm = 96.0 / 25.4;

QColorSpace spaceForKey(const QString& key) {
    if (key == QStringLiteral("DisplayP3")) {
        return QColorSpace(QColorSpace::DisplayP3);
    }
    if (key == QStringLiteral("AdobeRgb1998")) {
        return QColorSpace(QColorSpace::AdobeRgb);
    }
    return QColorSpace(QColorSpace::SRgb);
}

QString keyForSpace(const QColorSpace& space) {
    switch (space.primaries()) {
    case QColorSpace::Primaries::DciP3D65:
        return QStringLiteral("DisplayP3");
    case QColorSpace::Primaries::AdobeRgb:
        return QStringLiteral("AdobeRgb1998");
    default:
        return QStringLiteral("Srgb");
    }
}

QWidget* scrollable(QWidget* panel, QWidget* parent) {
    auto* area = new QScrollArea(parent);
    area->setWidget(panel);
    area->setWidgetResizable(true);
    area->setFrameShape(QFrame::NoFrame);
    area->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    const int scrollBar = area->style()->pixelMetric(QStyle::PM_ScrollBarExtent);
    area->setMinimumWidth(panel->minimumSizeHint().width() + scrollBar + 4);
    return area;
}

const QString kProjectFilter = QStringLiteral("LumaZine (*.lumazine)");

/// Screen calibration: a bar that should be 100 mm long.
class CalibrationBar : public QWidget {
public:
    explicit CalibrationBar(double pxPerMm, QWidget* parent) : QWidget(parent), m_ppm(pxPerMm) {
        setMinimumSize(static_cast<int>(std::ceil(100.0 * m_ppm)) + 8, 34);
    }
    double barLength() const { return 100.0 * m_ppm; }

protected:
    void paintEvent(QPaintEvent*) override {
        QPainter p(this);
        p.setRenderHint(QPainter::Antialiasing);
        p.setPen(QPen(palette().color(QPalette::WindowText), 2.0));
        const double y = height() / 2.0;
        const double x0 = 4.0;
        const double len = barLength();
        p.drawLine(QPointF(x0, y), QPointF(x0 + len, y));
        for (int i = 0; i <= 10; ++i) {
            const double x = x0 + len * i / 10.0;
            const double h = (i % 5 == 0) ? 12.0 : 6.0;
            p.drawLine(QPointF(x, y - h), QPointF(x, y + h));
        }
    }

private:
    double m_ppm;
};

} // namespace

// ------------------------------------------------------------------------------- setup

MainWindow::MainWindow(bool persistSettings, const QStringList& initialPaths, QWidget* parent)
    : KXmlGuiWindow(parent), m_bridge(new Bridge(persistSettings, this)) {
    setObjectName(QStringLiteral("LumaZineMainWindow"));
    setAcceptDrops(true);
    KColorSchemeManager::instance();

    m_probe = m_bridge->queryObject("wayland_probe");
    m_state = m_bridge->queryObject("state");

    // The canvas sits in the work area, whose bars dock at its edges (inside the docks).
    m_workArea = new lumaprint::WorkArea(this);
    setCentralWidget(m_workArea);
    m_noticeTimer.setSingleShot(true);
    connect(&m_noticeTimer, &QTimer::timeout, this, [this] {
        m_noticeText.clear();
        if (m_canvas) {
            m_canvas->hideNotice();
        }
    });

    m_hint = new QLabel(statusBar());
    m_spaceLabel = new QLabel(statusBar());
    m_zoomLabel = new QLabel(statusBar());
    m_spaceLabel->setToolTip(T("Colour space of the canvas surface (the rest of the window is sRGB)"));
    statusBar()->addWidget(m_hint, 1);
    statusBar()->addPermanentWidget(m_spaceLabel);
    statusBar()->addPermanentWidget(m_zoomLabel);

    setupDocks();
    setupActions();
    setupWorkAreaBars();
    createCanvas();

    setupGUI(QSize(1440, 900), Default, QStringLiteral("lumazine-kdeui.rc"));
    setCorner(Qt::TopLeftCorner, Qt::LeftDockWidgetArea);
    setCorner(Qt::BottomLeftCorner, Qt::LeftDockWidgetArea);
    setCorner(Qt::TopRightCorner, Qt::RightDockWidgetArea);
    setCorner(Qt::BottomRightCorner, Qt::RightDockWidgetArea);
    setDockOptions(dockOptions() & ~QMainWindow::AnimatedDocks);
    m_dragLeaveDelay = new QTimer(this);
    m_dragLeaveDelay->setSingleShot(true);
    m_dragLeaveDelay->setInterval(80);
    connect(m_dragLeaveDelay, &QTimer::timeout, this, [this] {
        QDragLeaveEvent leave;
        KXmlGuiWindow::event(&leave);
    });
    // A dock saved as floating does not appear on Wayland until it is shown again.
    QTimer::singleShot(0, this, [this] {
        for (QDockWidget* dock : findChildren<QDockWidget*>()) {
            if (dock->isFloating() && dock->isVisible()) {
                dock->hide();
                dock->show();
            }
        }
    });
    applyContainerTitles();

    connect(m_bridge, &Bridge::changed, this, &MainWindow::refresh);
    connect(m_bridge, &Bridge::notice, this, &MainWindow::showNotice);
    qApp->installEventFilter(this);

    refresh();
    if (!initialPaths.isEmpty()) {
        QTimer::singleShot(0, this, [this, initialPaths] {
            if (initialPaths.size() == 1 && initialPaths.first().endsWith(QStringLiteral(".lumazine"))) {
                openPath(initialPaths.first());
            } else {
                importPaths(initialPaths);
            }
        });
    }
}

MainWindow::~MainWindow() {
    qApp->removeEventFilter(this);
}

void MainWindow::setupDocks() {
    auto makeDock = [this](const QString& name, const QString& title, QWidget* content, Qt::DockWidgetArea area) {
        auto* dock = new QDockWidget(title, this);
        dock->setObjectName(name);
        dock->setWidget(content);
        dock->setFeatures(QDockWidget::DockWidgetMovable | QDockWidget::DockWidgetClosable |
                          QDockWidget::DockWidgetFloatable);
        addDockWidget(area, dock);
        return dock;
    };

    m_spreads = new SpreadsDock(m_bridge, this);
    m_spreadsDock = makeDock(QStringLiteral("sheetsDock"), T("Sheet list"), m_spreads, Qt::LeftDockWidgetArea);
    connect(m_spreads, &SpreadsDock::filesDropped, this,
            [this](const QStringList& paths, int spread, qint64 slot) { importPaths(paths, spread, slot); });
    connect(m_spreadsDock, &QDockWidget::dockLocationChanged, this, [this](Qt::DockWidgetArea a) {
        m_spreads->setHorizontal(a == Qt::TopDockWidgetArea || a == Qt::BottomDockWidgetArea);
    });

    m_pool = new PoolDock(m_bridge, this);
    m_poolDock = makeDock(QStringLiteral("poolDock"), T("Image pool"), m_pool, Qt::RightDockWidgetArea);
    connect(m_pool, &PoolDock::addRequested, this, &MainWindow::addImages);
    connect(m_pool, &PoolDock::filesDropped, this, [this](const QStringList& paths) { importPaths(paths); });
    connect(m_poolDock, &QDockWidget::dockLocationChanged, this, [this](Qt::DockWidgetArea a) {
        m_pool->setHorizontal(a == Qt::TopDockWidgetArea || a == Qt::BottomDockWidgetArea);
    });

    m_settingsTabs = new QTabWidget(this);
    m_settingsTabs->setDocumentMode(true);
    m_format = new FormatPanel(m_bridge, this);
    m_layout = new LayoutPanel(m_bridge, this);
    m_output = new OutputPanel(m_bridge, this);
    m_settingsTabs->addTab(scrollable(m_format, this), T("Format"));
    m_settingsTabs->addTab(scrollable(m_layout, this), T("Layout"));
    m_settingsTabs->addTab(scrollable(m_output, this), T("Output"));
    m_settingsTabs->setCurrentIndex(1);
    connect(m_output, &OutputPanel::calibrateRequested, this, &MainWindow::showDuplexCalibration);
    connect(m_output, &OutputPanel::exportRequested, this, &MainWindow::exportSheets);
    m_settingsDock = makeDock(QStringLiteral("settingsDock"), T("Settings"), m_settingsTabs, Qt::RightDockWidgetArea);
    splitDockWidget(m_settingsDock, m_poolDock, Qt::Vertical);
    resizeDocks({m_spreadsDock, m_settingsDock}, {240, 380}, Qt::Horizontal);
    resizeDocks({m_settingsDock, m_poolDock}, {560, 300}, Qt::Vertical);
    m_pool->setHorizontal(false);
    m_spreads->setHorizontal(false);
}

void MainWindow::setupActions() {
    KActionCollection* ac = actionCollection();

    // --- File ------------------------------------------------------------------------
    QAction* newAct = KStandardAction::openNew(this, &MainWindow::newProject, ac);
    newAct->setText(T("New Zine"));
    QAction* open = KStandardAction::open(this, &MainWindow::openProject, ac);
    open->setText(T("Open Project…"));
    m_recent = new KActionMenu(QIcon::fromTheme(QStringLiteral("document-open-recent")), T("Recent projects"), this);
    ac->addAction(QStringLiteral("file_open_recent"), m_recent);
    QAction* save = KStandardAction::save(this, [this] { saveProject(false); }, ac);
    save->setText(T("Save Project"));
    QAction* saveAs = KStandardAction::saveAs(this, [this] { saveProject(true); }, ac);
    saveAs->setText(T("Save As…"));
    ac->setDefaultShortcuts(saveAs, {}); // Ctrl+Shift+S is "Soft proof" (as in the egui shell)
    QAction* add = ac->addAction(QStringLiteral("add_images"), this, &MainWindow::addImages);
    add->setText(T("Add images…"));
    add->setIcon(QIcon::fromTheme(QStringLiteral("insert-image")));
    add->setToolTip(T("Choose images to add to the image pool (or drag and drop them here)"));
    QAction* print = KStandardAction::print(this, &MainWindow::showPrint, ac);
    print->setText(T("Print…"));
    QAction* exportAct = ac->addAction(QStringLiteral("export_sheets"), this, &MainWindow::exportSheets);
    exportAct->setText(T("Export all sheets as PNG…"));
    exportAct->setIcon(QIcon::fromTheme(QStringLiteral("document-export")));
    ac->setDefaultShortcut(exportAct, QKeySequence(Qt::CTRL | Qt::Key_E));
    KStandardAction::quit(this, &QWidget::close, ac);

    // --- Edit ------------------------------------------------------------------------
    m_undo = KStandardAction::undo(this, [this] { m_bridge->op("undo"); }, ac);
    m_redo = KStandardAction::redo(this, [this] { m_bridge->op("redo"); }, ac);
    ac->setDefaultShortcuts(m_redo, {QKeySequence(Qt::CTRL | Qt::Key_Y), QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_Z)});
    m_delete = ac->addAction(QStringLiteral("delete_selection"), this, [this] { m_bridge->op("delete_selection"); });
    m_delete->setText(T("Delete selection"));
    m_delete->setIcon(QIcon::fromTheme(QStringLiteral("edit-delete")));
    ac->setDefaultShortcut(m_delete, QKeySequence(Qt::Key_Delete));

    // --- View ------------------------------------------------------------------------
    auto* viewGroup = new QActionGroup(this);
    m_spreadView = ac->addAction(QStringLiteral("view_spread"), this,
                                 [this] { m_bridge->op("mode", QJsonObject{{K("mode"), K("Spread")}}); });
    m_spreadView->setText(T("Spread"));
    m_spreadView->setToolTip(T("Edit active spread (Ctrl+1)"));
    m_spreadView->setIcon(QIcon::fromTheme(QStringLiteral("view-pages-facing")));
    m_spreadView->setCheckable(true);
    ac->setDefaultShortcut(m_spreadView, QKeySequence(Qt::CTRL | Qt::Key_1));
    m_sheetsView = ac->addAction(QStringLiteral("view_sheets"), this,
                                 [this] { m_bridge->op("mode", QJsonObject{{K("mode"), K("Sheets")}}); });
    m_sheetsView->setText(T("Print sheets"));
    m_sheetsView->setToolTip(T("Inspect imposed print sheets (Ctrl+2)"));
    m_sheetsView->setIcon(QIcon::fromTheme(QStringLiteral("distribute-horizontal-page")));
    m_sheetsView->setCheckable(true);
    ac->setDefaultShortcut(m_sheetsView, QKeySequence(Qt::CTRL | Qt::Key_2));
    viewGroup->addAction(m_spreadView);
    viewGroup->addAction(m_sheetsView);

    KStandardAction::zoomIn(this, [this] { if (m_canvas) m_canvas->zoomIn(); }, ac);
    KStandardAction::zoomOut(this, [this] { if (m_canvas) m_canvas->zoomOut(); }, ac);
    QAction* fit = KStandardAction::fitToPage(this, [this] { if (m_canvas) m_canvas->fitToWindow(); }, ac);
    fit->setText(T("Fit to window"));
    ac->setDefaultShortcut(fit, QKeySequence(Qt::CTRL | Qt::Key_0));
    QAction* actual = KStandardAction::actualSize(this, [this] { if (m_canvas) m_canvas->actualSize(); }, ac);
    actual->setText(T("Actual size (100 %)"));
    ac->setDefaultShortcuts(actual, {});
    actual->setToolTip(T("Shows the paper in its real size (calibrate under Settings)"));

    m_zoomCombo = new QComboBox(this);
    m_zoomCombo->setToolTip(T("Zoom"));
    m_zoomCombo->addItem(T("Fit"), 0.0);
    for (double z : {0.25, 0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0}) {
        m_zoomCombo->addItem(QStringLiteral("%1 %").arg(qRound(z * 100.0)), z);
    }
    m_zoomCombo->setSizeAdjustPolicy(QComboBox::AdjustToContents);
    connect(m_zoomCombo, &QComboBox::activated, this, [this](int index) {
        if (!m_canvas) {
            return;
        }
        const double z = m_zoomCombo->itemData(index).toDouble();
        if (z <= 0.0) {
            m_canvas->fitToWindow();
        } else {
            m_canvas->setRealFactor(z);
        }
    });
    auto* zoomAction = new QWidgetAction(this);
    zoomAction->setDefaultWidget(m_zoomCombo);
    zoomAction->setText(T("Zoom"));
    ac->addAction(QStringLiteral("zoom_combo"), zoomAction);

    auto viewToggle = [this, ac](const char* name, const QString& text, const char* icon, const QKeySequence& key,
                                 auto handler) {
        auto* a = new KToggleAction(QIcon::fromTheme(QString::fromLatin1(icon)), text, this);
        ac->addAction(QString::fromLatin1(name), a);
        if (!key.isEmpty()) {
            ac->setDefaultShortcut(a, key);
        }
        connect(a, &QAction::triggered, this, [this, handler](bool on) {
            if (!m_refreshing) {
                handler(on);
            }
        });
        return a;
    };
    auto toggle = [this](const char* what) { m_bridge->op("toggle", QJsonObject{{K("what"), K(what)}}); };
    m_guides = viewToggle("view_frames", T("Slot frames"), "view-grid", QKeySequence(Qt::CTRL | Qt::Key_G),
                          [toggle](bool) { toggle("guides"); });
    m_guides->setToolTip(T("Show slot frames (Ctrl+G)"));
    m_grid = viewToggle("view_grid", T("Layout grid"), "grid-rectangular", QKeySequence(),
                        [toggle](bool) { toggle("grid"); });
    m_grid->setToolTip(T("Show 12×12 layout grid (drag on empty space to draw a new image frame)"));
    m_rulers = viewToggle("view_rulers", T("Rulers"), "measure", QKeySequence(Qt::CTRL | Qt::Key_R),
                          [toggle](bool) { toggle("rulers"); });
    m_rulers->setToolTip(T("Show rulers (Ctrl+R)"));
    m_rulers->setIcon(lumaprint::imageActionIcon(lumaprint::ImageIconKind::Ruler)); // Breeze's has arrows

    m_backdrop = lumaprint::createBackdropAction(
        this, [this](const QString& tone) { m_bridge->op("backdrop", QJsonObject{{K("tone"), tone}}); });
    ac->addAction(QStringLiteral("view_backdrop"), m_backdrop);

    m_gridStyle = new KSelectAction(T("Grid view"), this);
    const QJsonArray gridStyles = m_bridge->queryArray("grid_styles");
    QStringList gridLabels;
    for (const QJsonValue& v : gridStyles) {
        gridLabels.append(str(v.toObject(), "label"));
    }
    m_gridStyle->setItems(gridLabels);
    ac->addAction(QStringLiteral("view_grid_style"), m_gridStyle);
    connect(m_gridStyle, &KSelectAction::indexTriggered, this, [this, gridStyles](int i) {
        m_bridge->op("grid_style", QJsonObject{{K("style"), str(gridStyles.at(i).toObject(), "key")}});
    });

    auto softproofOp = [this](const char* field, const QJsonValue& v) {
        m_bridge->op("softproof", QJsonObject{{K(field), v}});
    };
    m_softproof = viewToggle("view_softproof", T("Soft proof"), "color-management",
                             QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_S),
                             [softproofOp](bool on) { softproofOp("enabled", on); });
    m_paperWhite = viewToggle("view_paper_white", T("Simulate paper white"), "color-picker-white",
                              QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_W),
                              [softproofOp](bool on) { softproofOp("paper_white", on); });
    m_gamut = viewToggle("view_gamut_warning", T("Gamut warning"), "data-warning",
                         QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_G),
                         [softproofOp](bool on) { softproofOp("gamut_warning", on); });
    m_gamut->setToolTip(T("Highlights colors that cannot be printed (Ctrl+Shift+G)"));
    m_light = new KSelectAction(QIcon::fromTheme(QStringLiteral("light-bulb")), T("Viewing light"), this);
    ac->addAction(QStringLiteral("view_light"), m_light);
    connect(m_light, &KSelectAction::indexTriggered, this, [this, softproofOp](int i) {
        const QJsonArray lights = arr(obj(m_state, "softproof"), "lights");
        if (i >= 0 && i < lights.size()) {
            softproofOp("light", lights.at(i).toObject().value(QStringLiteral("key")));
        }
    });

    auto* panels = new KActionMenu(QIcon::fromTheme(QStringLiteral("view-split-left-right")), T("Panels"), this);
    ac->addAction(QStringLiteral("view_panels"), panels);
    for (QDockWidget* dock : {m_spreadsDock, m_poolDock, m_settingsDock}) {
        panels->addAction(dock->toggleViewAction());
    }
    ac->setDefaultShortcut(m_spreadsDock->toggleViewAction(), QKeySequence(Qt::Key_F8));
    ac->addAction(QStringLiteral("toggle_sheets_dock"), m_spreadsDock->toggleViewAction());
    ac->setDefaultShortcut(m_spreadsDock->toggleViewAction(), QKeySequence(Qt::Key_F8));
    ac->addAction(QStringLiteral("toggle_pool_dock"), m_poolDock->toggleViewAction());
    ac->setDefaultShortcut(m_poolDock->toggleViewAction(), QKeySequence(Qt::Key_F9));
    ac->addAction(QStringLiteral("toggle_settings_dock"), m_settingsDock->toggleViewAction());
    ac->setDefaultShortcut(m_settingsDock->toggleViewAction(), QKeySequence(Qt::Key_F10));

    // --- Pages -----------------------------------------------------------------------
    QAction* addPages = ac->addAction(QStringLiteral("pages_add"), this, [this] { m_bridge->op("add_pages"); });
    addPages->setText(T("Add 4 pages (one sheet)"));
    addPages->setIcon(QIcon::fromTheme(QStringLiteral("list-add")));
    m_removePages = ac->addAction(QStringLiteral("pages_remove"), this, [this] { m_bridge->op("remove_pages"); });
    m_removePages->setText(T("Remove the last 4 pages"));
    m_removePages->setIcon(QIcon::fromTheme(QStringLiteral("list-remove")));
    QAction* distribute = ac->addAction(QStringLiteral("distribute_pool"), this, [this] { m_bridge->op("distribute"); });
    distribute->setText(T("Distribute pool onto sheets"));
    distribute->setToolTip(T("Automatically distributes unplaced pool images onto free slots"));
    distribute->setIcon(QIcon::fromTheme(QStringLiteral("distribute-randomize")));

    // --- Image -----------------------------------------------------------------------
    auto image = [this](const char* action, QJsonObject extra = {}) {
        extra.insert(K("action"), K(action));
        m_bridge->op("image", extra);
    };
    auto imageAct = [this, ac](const char* name, const QString& text, const char* icon, auto handler) {
        QAction* a = ac->addAction(QString::fromLatin1(name), this, handler);
        a->setText(text);
        if (icon) {
            a->setIcon(QIcon::fromTheme(QString::fromLatin1(icon)));
        }
        a->setPriority(QAction::LowPriority);
        m_imageActions.append(a);
        return a;
    };
    auto* fitGroup = new QActionGroup(this);
    m_fit = imageAct("image_fit", T("Fit image"), nullptr, [image] { image("fit"); });
    m_fit->setIcon(lumaprint::imageActionIcon(lumaprint::ImageIconKind::Fit));
    m_fit->setToolTip(T("Fit image (entire image visible in the slot, default)"));
    m_fill = imageAct("image_fill", T("Fill area"), nullptr, [image] { image("fill"); });
    m_fill->setIcon(lumaprint::imageActionIcon(lumaprint::ImageIconKind::Fill));
    m_fill->setToolTip(T("Fill area (fill the slot completely)"));
    for (QAction* a : {m_fit, m_fill}) {
        a->setCheckable(true);
        fitGroup->addAction(a);
    }
    m_alignMenu = new KActionMenu(lumaprint::alignPositionIcon(4), T("Position in the frame"), this);
    m_alignMenu->setPopupMode(QToolButton::InstantPopup);
    m_alignMenu->setToolTip(T("Where a fitted image sits when it does not fill the frame (e.g. at the top edge)."));
    ac->addAction(QStringLiteral("image_align"), m_alignMenu);
    m_imageActions.append(m_alignMenu);
    const char* axis[] = {"Start", "Center", "End"};
    const QString labels[] = {T("Top left"),    T("Top center"),    T("Top right"),
                              T("Center left"), T("Center"),        T("Center right"),
                              T("Bottom left"), T("Bottom center"), T("Bottom right")};
    auto* alignGroup = new QActionGroup(this);
    for (int row = 0; row < 3; ++row) {
        for (int col = 0; col < 3; ++col) {
            QAction* a = m_alignMenu->menu()->addAction(lumaprint::alignPositionIcon(row * 3 + col), labels[row * 3 + col]);
            a->setCheckable(true);
            const QJsonObject align{{K("horizontal"), K(axis[col])}, {K("vertical"), K(axis[row])}};
            a->setData(align.toVariantMap());
            alignGroup->addAction(a);
            m_alignActions.append(a);
            connect(a, &QAction::triggered, this, [image, align] { image("align", QJsonObject{{K("align"), align}}); });
        }
        if (row < 2) {
            m_alignMenu->menu()->addSeparator();
        }
    }
    imageAct("image_rotate_left", T("Rotate 90° left"), "object-rotate-left", [image] { image("rotate_left"); });
    imageAct("image_rotate_right", T("Rotate 90° right"), "object-rotate-right", [image] { image("rotate_right"); });
    imageAct("image_flip_h", T("Flip horizontally"), nullptr, [image] { image("flip_h"); })
        ->setIcon(lumaprint::imageActionIcon(lumaprint::ImageIconKind::FlipHorizontal));
    imageAct("image_flip_v", T("Flip vertically"), nullptr, [image] { image("flip_v"); })
        ->setIcon(lumaprint::imageActionIcon(lumaprint::ImageIconKind::FlipVertical));
    QAction* remove = imageAct("image_remove", T("Remove image from this slot"), nullptr, [image] { image("remove"); });
    remove->setIcon(lumaprint::imageActionIcon(lumaprint::ImageIconKind::RemoveFromSlot));
    remove->setToolTip(T("Remove image from this slot (stays in the pool)"));

    m_allImages = new KActionMenu(QIcon::fromTheme(QStringLiteral("view-list-icons")), T("All images"), this);
    ac->addAction(QStringLiteral("all_images"), m_allImages);
    auto all = [this](const char* action) { m_bridge->op("all_images", QJsonObject{{K("action"), K(action)}}); };
    m_allImages->menu()->addAction(T("Fit into frame"), this, [all] { all("fit"); });
    m_allImages->menu()->addAction(T("Fill frame"), this, [all] { all("fill"); });
    QAction* removeAll = m_allImages->menu()->addAction(T("Remove from frames"), this, [all] { all("remove"); });
    removeAll->setToolTip(T("The photos stay in the pool, the frames stay empty."));
    m_allImages->menu()->setToolTipsVisible(true);

    // --- Settings --------------------------------------------------------------------
    m_defaultFit = new KSelectAction(T("Default image fit"), this);
    m_defaultFit->setItems({T("Fit image (entire image visible)"), T("Fill area (fill slot completely)")});
    ac->addAction(QStringLiteral("settings_default_fit"), m_defaultFit);
    connect(m_defaultFit, &KSelectAction::indexTriggered, this, [this](int i) {
        m_bridge->op("default_fit", QJsonObject{{K("fit"), i == 1 ? K("Fill") : K("Fit")}});
    });
    ac->addAction(QStringLiteral("settings_colorscheme"), KColorSchemeMenu::createMenu(KColorSchemeManager::instance(), this));
    m_displayStatus = new QAction(this);
    m_displayStatus->setEnabled(false);
    ac->addAction(QStringLiteral("settings_display_status"), m_displayStatus);
    QAction* calibrate = ac->addAction(QStringLiteral("settings_calibrate"), this, &MainWindow::calibrateScreen);
    calibrate->setText(T("Calibrate screen size…"));
    calibrate->setIcon(QIcon::fromTheme(QStringLiteral("measure")));
    QAction* duplex = ac->addAction(QStringLiteral("settings_duplex"), this, &MainWindow::showDuplexCalibration);
    duplex->setText(T("Duplex calibration…"));
    duplex->setIcon(QIcon::fromTheme(QStringLiteral("document-print-direct")));

    // --- Help ------------------------------------------------------------------------
    setHelpMenuEnabled(false);
    QAction* about = KStandardAction::aboutApp(this, &MainWindow::showAbout, ac);
    about->setText(T("About LumaZine…"));
    auto* helpMenu = new KHelpMenu(this, KAboutData::applicationData());
    KStandardAction::aboutKDE(helpMenu, &KHelpMenu::aboutKDE, ac);

    for (const char* name : {"edit_undo", "edit_redo", "view_zoom_in", "view_zoom_out", "view_softproof", "view_gamut_warning"}) {
        if (QAction* a = ac->action(QString::fromLatin1(name))) {
            a->setPriority(QAction::LowPriority);
        }
    }
}

// ------------------------------------------------------------------------------- canvas

void MainWindow::createCanvas() {
    // The surface asks for the colour space the compositor recommends for this monitor; the
    // preview is rendered into it (corrected below if the compositor does not apply it).
    QString key = str(m_probe, "recommended_space");
    if (key.isEmpty() || !flag(m_probe, "protocol_supported")) {
        key = QStringLiteral("Srgb");
    }
    m_surfaceKey = key;
    if (str(m_state, "display_space") != key) {
        m_bridge->op("display_space", QJsonObject{{K("space"), key}});
    }
    if (m_container) {
        m_container->deleteLater();
        m_container = nullptr;
    }
    m_canvas = new CanvasWindow(m_bridge, spaceForKey(key));
    m_container = QWidget::createWindowContainer(m_canvas, m_workArea->canvasHost());
    m_container->setFocusPolicy(Qt::StrongFocus);
    m_container->setAcceptDrops(true);
    m_container->setMinimumSize(320, 240);
    m_container->installEventFilter(this);
    m_canvas->setDragFallback(this, m_workArea);
    connect(m_canvas, &CanvasWindow::noticeClosed, this, [this] {
        m_noticeTimer.stop();
        m_noticeText.clear();
    });
    m_workArea->setCanvas(m_container);

    connect(m_canvas, &CanvasWindow::zoomChanged, this, &MainWindow::refreshZoom);
    connect(m_canvas, &CanvasWindow::contextMenuRequested, this, &MainWindow::showCanvasContextMenu);
    connect(m_canvas, &CanvasWindow::keyForwarded, this, &MainWindow::forwardKey);
    connect(m_canvas, &CanvasWindow::dragRequested, this, &MainWindow::startCanvasDrag);
    connect(m_canvas, &CanvasWindow::filesDropped, this, [this](const QStringList& paths, qint64 slot) {
        importPaths(paths, m_state.value(QStringLiteral("active_spread")).toInt(), slot);
    });
    connect(m_canvas, &CanvasWindow::surfaceColorSpaceKnown, this, &MainWindow::onSurfaceColorSpace);
    connect(m_canvas, &QWindow::screenChanged, this, [this](QScreen*) { updateScreenScale(); });
    m_canvas->setUiPalette(palette());
    updateScreenScale();
    m_canvas->refreshFromModel();
}

void MainWindow::onSurfaceColorSpace(const QColorSpace& applied) {
    QString key = keyForSpace(applied);
    // Without wp_color_manager_v1 the compositor treats the surface as sRGB.
    if (!flag(m_probe, "protocol_supported")) {
        key = QStringLiteral("Srgb");
    }
    if (str(m_state, "display_space") != key) {
        m_bridge->op("display_space", QJsonObject{{K("space"), key}});
    }
    refresh();
}

void MainWindow::updateScreenScale() {
    if (!m_canvas) {
        return;
    }
    QScreen* screen = m_canvas->screen() ? m_canvas->screen() : QGuiApplication::primaryScreen();
    const double dpr = screen ? screen->devicePixelRatio() : 1.0;
    double ppm = kNominalPxPerMm;
    const QJsonValue cal = m_state.value(QStringLiteral("screen_px_per_mm"));
    if (cal.isDouble() && cal.toDouble() > 0.5) {
        ppm = cal.toDouble() / std::max(0.25, dpr); // stored in physical pixels per mm
    } else if (screen && screen->physicalSize().width() > 10.0) {
        ppm = screen->geometry().width() / screen->physicalSize().width();
    }
    m_canvas->setPixelsPerMm(ppm);
}

void MainWindow::setupWorkAreaBars() {
    // Image bar: the actions of the Image menu and the zoom of the photo, at any edge (at first
    // standing at the left edge, so the text bar has the top to itself).
    QToolBar* image = m_workArea->addBar(QStringLiteral("imageBar"), T("Image toolbar"), Qt::AllToolBarAreas,
                                         Qt::LeftToolBarArea);
    image->addAction(m_fit);
    image->addAction(m_fill);
    image->addAction(m_alignMenu);
    if (auto* button = qobject_cast<QToolButton*>(image->widgetForAction(m_alignMenu))) {
        button->setPopupMode(QToolButton::InstantPopup);
    }
    image->addSeparator();
    for (const char* name : {"image_rotate_left", "image_rotate_right", "image_flip_h", "image_flip_v"}) {
        image->addAction(actionCollection()->action(QString::fromLatin1(name)));
    }
    image->addSeparator();
    image->addAction(actionCollection()->action(QStringLiteral("image_remove")));
    image->addSeparator();
    m_photoZoom = new PhotoZoom(m_bridge, image);
    image->addWidget(m_photoZoom);
    connect(image, &QToolBar::orientationChanged, m_photoZoom, &PhotoZoom::setOrientation);

    // Text bar: the format of the edited text, in the print sheet view the sheet sides. Its
    // fields only fit lying down: top or bottom.
    QToolBar* text = m_workArea->addBar(QStringLiteral("textBar"), T("Text and sheet sides"),
                                        Qt::TopToolBarArea | Qt::BottomToolBarArea);
    m_strip = new ActionStrip(m_bridge, text);
    text->addWidget(m_strip);

    if (auto* panels = qobject_cast<KActionMenu*>(actionCollection()->action(QStringLiteral("view_panels")))) {
        panels->addSeparator();
        panels->addAction(image->toggleViewAction());
        panels->addAction(text->toggleViewAction());
    }
    m_workArea->restoreLayout();
    m_photoZoom->setOrientation(image->orientation());
}

void MainWindow::applyContainerTitles() {
    // Titles of our own menus and toolbars: the .rc file is not translated.
    if (auto* m = qobject_cast<QMenu*>(guiFactory()->container(QStringLiteral("pages"), this))) {
        m->setTitle(T("&Pages"));
    }
    if (auto* m = qobject_cast<QMenu*>(guiFactory()->container(QStringLiteral("image"), this))) {
        m->setTitle(T("&Image"));
    }
    if (QWidget* tb = guiFactory()->container(QStringLiteral("mainToolBar"), this)) {
        tb->setWindowTitle(T("Main toolbar"));
    }
}

void MainWindow::saveNewToolbarConfig() {
    KXmlGuiWindow::saveNewToolbarConfig();
    applyContainerTitles();
}

// ------------------------------------------------------------------------------- refresh

void MainWindow::refresh() {
    if (m_refreshing) {
        m_refreshAgain = true;
        return;
    }
    const QScopedValueRollback guard(m_refreshing, true);
    do {
        m_refreshAgain = false;
        m_state = m_bridge->queryObject("state");
        setCaption(str(m_state, "title"), false);
        setWindowTitle(str(m_state, "title"));

        m_undo->setEnabled(flag(m_state, "can_undo"));
        m_redo->setEnabled(flag(m_state, "can_redo"));
        const bool spread = str(m_state, "mode") != QStringLiteral("Sheets");
        m_spreadView->setChecked(spread);
        m_sheetsView->setChecked(!spread);
        m_sheetsView->setText(T("Print sheets"));
        m_sheetsView->setIconText(
            Tf("Print sheets ({count})", {{"count", QString::number(m_state.value(QStringLiteral("sheet_count")).toInt())}}));
        m_delete->setEnabled(flag(m_state, "has_selection"));
        m_guides->setChecked(flag(m_state, "show_guides"));
        m_grid->setChecked(flag(m_state, "show_grid"));
        m_rulers->setChecked(flag(m_state, "show_rulers"));
        lumaprint::setBackdropAction(m_backdrop, str(m_state, "canvas_backdrop"));
        m_gridStyle->setCurrentItem(str(m_state, "grid_style") == QStringLiteral("DashedLines") ? 1 : 0);
        m_defaultFit->setCurrentItem(str(m_state, "default_fit") == QStringLiteral("Fill") ? 1 : 0);
        m_removePages->setEnabled(flag(m_state, "can_remove_pages"));

        const QJsonObject sp = obj(m_state, "softproof");
        m_softproof->setChecked(flag(sp, "enabled"));
        m_paperWhite->setChecked(flag(sp, "paper_white"));
        m_paperWhite->setEnabled(flag(sp, "enabled"));
        m_gamut->setChecked(flag(sp, "gamut_warning"));
        QStringList lights;
        int lightIndex = -1;
        const QJsonArray lightList = arr(sp, "lights");
        for (int i = 0; i < lightList.size(); ++i) {
            lights.append(str(lightList.at(i).toObject(), "label"));
            if (lightList.at(i).toObject().value(QStringLiteral("key")) == sp.value(QStringLiteral("light"))) {
                lightIndex = i;
            }
        }
        if (m_light->items() != lights) {
            m_light->setItems(lights);
        }
        m_light->setCurrentItem(lightIndex);
        m_light->setEnabled(flag(sp, "enabled"));

        // Image actions: only with a selected frame holding a photo.
        const QJsonObject photo = obj(m_state, "photo");
        const bool hasPhoto = spread && !photo.isEmpty();
        for (QAction* a : std::as_const(m_imageActions)) {
            a->setEnabled(hasPhoto);
        }
        m_fit->setChecked(hasPhoto && str(photo, "fit") == QStringLiteral("Fit"));
        m_fill->setChecked(hasPhoto && str(photo, "fit") == QStringLiteral("Fill"));
        m_alignMenu->setEnabled(hasPhoto && str(photo, "fit") == QStringLiteral("Fit"));
        const QJsonObject align = obj(photo, "align");
        for (QAction* a : std::as_const(m_alignActions)) {
            const QVariantMap d = a->data().toMap();
            a->setChecked(hasPhoto && d.value(QStringLiteral("horizontal")).toString() == str(align, "horizontal") &&
                          d.value(QStringLiteral("vertical")).toString() == str(align, "vertical"));
        }
        lumaprint::showAlignPosition(m_alignMenu, m_alignActions);
        m_allImages->setEnabled(flag(m_state, "any_placed"));

        const QString spaceName = str(m_state, "display_space_name");
        m_spaceLabel->setText(spaceName);
        m_displayStatus->setText(Tf("Monitor: {space}", {{"space", spaceName}}));
        refreshRecent();
        m_strip->refresh(m_state);
        m_photoZoom->refresh(m_state);
        if (m_canvas) {
            updateScreenScale();
            m_canvas->refreshFromModel();
        }
        refreshZoom();
        if (m_duplex && m_duplex->isVisible()) {
            m_duplex->refresh();
        }
    } while (m_refreshAgain);
}

void MainWindow::refreshRecent() {
    QMenu* menu = m_recent->menu();
    menu->clear();
    const QJsonArray recent = arr(m_state, "recent_projects");
    for (const QJsonValue& v : recent) {
        const QJsonObject r = v.toObject();
        const QString path = str(r, "path");
        if (!QFileInfo::exists(path)) {
            continue;
        }
        QAction* a = menu->addAction(str(r, "name"), this, [this, path] { whenDiscarded([this, path] { openPath(path); }); });
        a->setToolTip(path);
    }
    menu->setToolTipsVisible(true);
    m_recent->setEnabled(!menu->isEmpty());
    if (!menu->isEmpty()) {
        menu->addSeparator();
        menu->addAction(QIcon::fromTheme(QStringLiteral("edit-clear-history")), T("Clear list"), this,
                        [this] { m_bridge->op("clear_recent"); });
    }
}

void MainWindow::refreshZoom() {
    if (!m_canvas) {
        return;
    }
    m_zoomLabel->setText(m_canvas->zoomLabel());
    const QSignalBlocker block(m_zoomCombo);
    if (m_canvas->isFit()) {
        m_zoomCombo->setCurrentIndex(0);
        m_zoomCombo->setItemText(0, m_canvas->zoomLabel());
    } else {
        m_zoomCombo->setItemText(0, T("Fit"));
        const double z = m_canvas->realFactor();
        int best = -1;
        for (int i = 1; i < m_zoomCombo->count(); ++i) {
            if (std::abs(m_zoomCombo->itemData(i).toDouble() - z) < 0.005) {
                best = i;
            }
        }
        m_zoomCombo->setCurrentIndex(best);
        if (best < 0) {
            m_zoomCombo->setPlaceholderText(m_canvas->zoomLabel());
        }
    }
}

void MainWindow::showNotice(bool error, const QString& text) {
    m_noticeError = error;
    m_noticeText = text;
    const KColorScheme scheme(QPalette::Active, KColorScheme::Window);
    const QColor accent =
        error ? scheme.foreground(KColorScheme::NegativeText).color() : palette().color(QPalette::Highlight);
    if (m_canvas) {
        m_canvas->showNotice(error, text, accent);
    }
    if (error) {
        m_noticeTimer.stop();
    } else {
        m_noticeTimer.start(6000);
    }
}

// ------------------------------------------------------------------------------- files

void MainWindow::whenDiscarded(const std::function<void()>& then) {
    if (!flag(m_state, "modified")) {
        then();
        return;
    }
    const QString name = str(m_state, "project_path").isEmpty()
                             ? T("The new zine")
                             : QFileInfo(str(m_state, "project_path")).fileName();
    const auto answer = KMessageBox::warningTwoActionsCancel(
        this, QStringLiteral("%1: %2").arg(name, T("the changes are lost if you do not save them.")),
        T("Save changes?"), KGuiItem(T("Save"), QStringLiteral("document-save")),
        KGuiItem(T("Don't save"), QStringLiteral("edit-delete")),
        KGuiItem(T("Cancel"), QStringLiteral("dialog-cancel")));
    if (answer == KMessageBox::PrimaryAction) {
        if (saveProject(false)) {
            then();
        }
    } else if (answer == KMessageBox::SecondaryAction) {
        then();
    }
}

void MainWindow::newProject() {
    whenDiscarded([this] { m_bridge->op("new"); });
}

void MainWindow::openProject() {
    whenDiscarded([this] {
        const QString start = str(m_state, "project_path");
        const QString file = QFileDialog::getOpenFileName(
            this, T("Open Project…"), start.isEmpty() ? QStandardPaths::writableLocation(QStandardPaths::DocumentsLocation) : start,
            kProjectFilter);
        if (!file.isEmpty()) {
            openPath(file);
        }
    });
}

void MainWindow::openPath(const QString& path) {
    QApplication::setOverrideCursor(Qt::WaitCursor);
    m_bridge->op("open", QJsonObject{{K("path"), path}});
    QApplication::restoreOverrideCursor();
}

bool MainWindow::saveProject(bool saveAs) {
    QString path = str(m_state, "project_path");
    if (saveAs || path.isEmpty()) {
        const QString start = path.isEmpty() ? QStandardPaths::writableLocation(QStandardPaths::DocumentsLocation) +
                                                   QLatin1Char('/') + str(m_state, "project_name") +
                                                   QStringLiteral(".lumazine")
                                             : path;
        path = QFileDialog::getSaveFileName(this, T("Save As…"), start, kProjectFilter);
        if (path.isEmpty()) {
            return false;
        }
        if (!path.endsWith(QStringLiteral(".lumazine"))) {
            path += QStringLiteral(".lumazine");
        }
    }
    QApplication::setOverrideCursor(Qt::WaitCursor);
    const bool ok = m_bridge->op("save", QJsonObject{{K("path"), path}}).toBool();
    QApplication::restoreOverrideCursor();
    return ok;
}

void MainWindow::addImages() {
    QStringList patterns;
    for (const char* ext : {"jpg", "jpeg", "png", "tif", "tiff", "webp"}) {
        patterns << QStringLiteral("*.%1").arg(QLatin1String(ext)) << QStringLiteral("*.%1").arg(QString::fromLatin1(ext).toUpper());
    }
    const QStringList files = QFileDialog::getOpenFileNames(
        this, T("Add images…"), QStandardPaths::writableLocation(QStandardPaths::PicturesLocation),
        QStringLiteral("%1 (%2)").arg(T("Images"), patterns.join(QLatin1Char(' '))));
    if (!files.isEmpty()) {
        importPaths(files);
    }
}

void MainWindow::importPaths(const QStringList& paths, int spread, qint64 slot) {
    QApplication::setOverrideCursor(Qt::WaitCursor);
    QJsonObject args{{K("paths"), QJsonArray::fromStringList(paths)}};
    if (spread >= 0) {
        args.insert(K("target"), slot >= 0 ? QJsonValue(QJsonObject{{K("Frame"), QJsonObject{{K("spread"), spread},
                                                                                            {K("slot"), slot}}}})
                                           : QJsonValue(QJsonObject{{K("Spread"), spread}}));
        m_bridge->op("drop_files", args);
    } else {
        m_bridge->op("import", args);
    }
    QApplication::restoreOverrideCursor();
}

void MainWindow::exportSheets() {
    const QString dir = QFileDialog::getExistingDirectory(this, T("Export all sheets as PNG…"),
                                                          QStandardPaths::writableLocation(QStandardPaths::PicturesLocation));
    if (dir.isEmpty()) {
        return;
    }
    QApplication::setOverrideCursor(Qt::WaitCursor);
    m_bridge->op("export_sheets", QJsonObject{{K("dir"), dir}});
    QApplication::restoreOverrideCursor();
}

void MainWindow::showPrint() {
    // Printing runs pass by pass (manual duplex): the Output tab holds the passes.
    m_settingsDock->show();
    m_settingsDock->raise();
    m_settingsTabs->setCurrentIndex(2);
}

void MainWindow::dragEnterEvent(QDragEnterEvent* event) {
    if (!lumaprint::localPathsFromMime(event->mimeData()).isEmpty()) {
        event->acceptProposedAction();
    }
}

void MainWindow::dropEvent(QDropEvent* event) {
    const QStringList paths = lumaprint::localPathsFromMime(event->mimeData());
    if (!paths.isEmpty()) {
        event->acceptProposedAction();
        importPaths(paths);
    }
}

// ------------------------------------------------------------------------------- canvas UI

void MainWindow::startCanvasDrag(const QJsonObject& payload) {
    auto* drag = new QDrag(m_container);
    drag->setMimeData(lumaprint::payloadMimeData(payload));
    drag->exec(Qt::MoveAction | Qt::CopyAction, Qt::MoveAction);
}

void MainWindow::fillImageMenu(QMenu* menu) {
    menu->addAction(m_fit);
    menu->addAction(m_fill);
    menu->addAction(m_alignMenu);
    menu->addSeparator();
    for (const char* name : {"image_rotate_left", "image_rotate_right", "image_flip_h", "image_flip_v"}) {
        menu->addAction(actionCollection()->action(QString::fromLatin1(name)));
    }
    menu->addSeparator();
    menu->addAction(actionCollection()->action(QStringLiteral("image_remove")));
}

void MainWindow::showCanvasContextMenu(const QJsonValue& context, const QPoint& globalPos) {
    if (!context.isObject()) {
        return;
    }
    const QJsonObject c = context.toObject();
    const qint64 slot = c.value(QStringLiteral("slot")).toInteger();
    const QJsonObject args{{K("slot"), slot}};
    QMenu menu(this);
    if (str(c, "kind") == QStringLiteral("text")) {
        menu.addAction(QIcon::fromTheme(QStringLiteral("edit-rename")), T("Edit text"), this,
                       [this, args] { m_bridge->op("edit_text", args); });
        menu.addAction(flag(c, "visible") ? T("Hide text") : T("Show text"), this,
                       [this, args] { m_bridge->op("toggle_text_visible", args); });
        if (flag(c, "empty")) {
            menu.addAction(T("Make image frame"), this, [this, args] { m_bridge->op("to_image_frame", args); });
        }
        menu.addSeparator();
        menu.addAction(QIcon::fromTheme(QStringLiteral("edit-delete")), T("Delete frame"), this,
                       [this, args] { m_bridge->op("delete_frame", args); });
    } else if (flag(c, "empty")) {
        menu.addAction(QIcon::fromTheme(QStringLiteral("insert-text")), T("Make text frame"), this,
                       [this, args] { m_bridge->op("to_text_frame", args); });
        menu.addSeparator();
        menu.addAction(QIcon::fromTheme(QStringLiteral("edit-delete")), T("Delete frame"), this,
                       [this, args] { m_bridge->op("delete_frame", args); });
    } else {
        refresh(); // the frame was selected: its image actions apply
        fillImageMenu(&menu);
        menu.addSeparator();
        menu.addAction(QIcon::fromTheme(QStringLiteral("edit-delete")), T("Delete frame"), this,
                       [this, args] { m_bridge->op("delete_frame", args); });
    }
    menu.exec(globalPos);
}

void MainWindow::forwardKey(QKeyEvent* event) {
    // The canvas is a window of its own: shortcuts of this window do not reach it by
    // themselves, so look them up in the action collection.
    const int key = event->key();
    if (key == Qt::Key_Control || key == Qt::Key_Shift || key == Qt::Key_Alt || key == Qt::Key_Meta) {
        return;
    }
    const Qt::KeyboardModifiers mods = event->modifiers() & ~Qt::KeypadModifier;
    if (key == Qt::Key_Escape && mods == Qt::NoModifier) {
        m_bridge->op("select_slot", QJsonObject{});
        event->accept();
        return;
    }
    auto trigger = [this, event](const QKeySequence& seq) {
        for (QAction* a : actionCollection()->actions()) {
            if (a->isEnabled() && a->shortcuts().contains(seq)) {
                a->trigger();
                event->accept();
                return true;
            }
        }
        return false;
    };
    if (trigger(QKeySequence(QKeyCombination(mods, Qt::Key(key))))) {
        return;
    }
    const bool symbol = key >= Qt::Key_Exclam && key <= Qt::Key_AsciiTilde && !(key >= Qt::Key_A && key <= Qt::Key_Z) &&
                        !(key >= Qt::Key_0 && key <= Qt::Key_9);
    if (symbol && (mods & Qt::ShiftModifier)) {
        trigger(QKeySequence(QKeyCombination(mods & ~Qt::ShiftModifier, Qt::Key(key))));
    }
}

bool MainWindow::eventFilter(QObject* watched, QEvent* event) {
    if (watched == m_container && m_canvas) {
        switch (event->type()) {
        case QEvent::DragEnter:
        case QEvent::DragMove:
        case QEvent::DragLeave:
        case QEvent::Drop:
            return m_canvas->handleDragEvent(event, false);
        default:
            break;
        }
    }
    if (event->type() == QEvent::ApplicationPaletteChange && m_canvas) {
        m_canvas->setUiPalette(QApplication::palette());
    }
    return KXmlGuiWindow::eventFilter(watched, event);
}

bool MainWindow::event(QEvent* event) {
    switch (event->type()) {
    case QEvent::DragLeave:
        if (m_dragLeaveDelay) {
            m_dragLeaveDelay->start();
            return true;
        }
        break;
    case QEvent::DragEnter:
    case QEvent::DragMove:
    case QEvent::Drop:
        if (m_dragLeaveDelay) {
            m_dragLeaveDelay->stop();
        }
        break;
    default:
        break;
    }
    return KXmlGuiWindow::event(event);
}

void MainWindow::closeEvent(QCloseEvent* event) {
    bool close = false;
    whenDiscarded([&close] { close = true; });
    if (!close) {
        event->ignore();
        return;
    }
    m_workArea->saveLayout();
    KXmlGuiWindow::closeEvent(event);
}

// ------------------------------------------------------------------------------- dialogs

void MainWindow::demo(const QString& path, const QString& scene) {
    importPaths({path});
    m_bridge->op("distribute");
    if (m_canvas) {
        m_canvas->hideNotice(); // the import notice is not part of the scene
    }
    m_bridge->op("select_spread", QJsonObject{{K("index"), scene == QStringLiteral("text") ? 0 : 1}});
    if (scene == QStringLiteral("sheets")) {
        m_bridge->op("mode", QJsonObject{{K("mode"), K("Sheets")}});
    } else if (scene == QStringLiteral("text")) {
        // Edits the first text frame of the cover, caret at the end.
        const QJsonObject overlay = m_bridge->queryObject("overlay", QJsonObject{{K("mm_per_px"), 0.3}});
        for (const QJsonValue& v : arr(overlay, "frames")) {
            if (str(v.toObject(), "kind") == QStringLiteral("text")) {
                m_bridge->op("edit_text", QJsonObject{{K("slot"), v.toObject().value(QStringLiteral("slot"))}});
                m_bridge->op("text.key", QJsonObject{{K("key"), K("End")}, {K("word"), true}});
                break;
            }
        }
    } else if (scene == QStringLiteral("image")) {
        const QJsonObject overlay = m_bridge->queryObject("overlay", QJsonObject{{K("mm_per_px"), 0.3}});
        for (const QJsonValue& v : arr(overlay, "frames")) {
            if (str(v.toObject(), "kind") == QStringLiteral("image") && !flag(v.toObject(), "empty")) {
                m_bridge->op("select_slot", QJsonObject{{K("slot"), v.toObject().value(QStringLiteral("slot"))}});
                break;
            }
        }
    }
    const int tab = scene == QStringLiteral("format") ? 0 : scene == QStringLiteral("output") ? 2 : 1;
    m_settingsTabs->setCurrentIndex(tab);
    if (scene == QStringLiteral("calibration")) {
        QTimer::singleShot(0, this, &MainWindow::showDuplexCalibration);
    }
}

void MainWindow::saveSnapshot(const QString& dir) {
    // The canvas is a native window that grab() leaves out: the container is filled with a
    // marker colour for the grab, and the canvas is drawn where the marker shows.
    const QColor marker(255, 0, 254);
    QPalette pal = m_container->palette();
    pal.setColor(QPalette::Window, marker);
    m_container->setPalette(pal);
    m_container->setAutoFillBackground(true);
    QImage window = grab().toImage().convertToFormat(QImage::Format_RGB32);
    window.setDevicePixelRatio(1.0); // the search and the drawing below work in device pixels
    m_container->setAutoFillBackground(false);
    QRect area;
    for (int y = 0; y < window.height(); ++y) {
        const auto* line = reinterpret_cast<const QRgb*>(window.constScanLine(y));
        for (int x = 0; x < window.width(); ++x) {
            if (line[x] == marker.rgb()) {
                area = area.united(QRect(x, y, 1, 1));
            }
        }
    }
    const QString windowPath = dir + QStringLiteral("/window.png");
    if (m_canvas && !area.isEmpty()) {
        // The canvas saves its next frame as shown; the window picture follows with it.
        connect(
            m_canvas, &lumaprint::CanvasBase::snapshotSaved, this,
            [window, area, windowPath](const QString& canvasPath) mutable {
                QImage canvas(canvasPath);
                canvas.setDevicePixelRatio(1.0);
                QPainter p(&window);
                p.drawImage(area, canvas);
                p.end();
                window.save(windowPath);
            },
            Qt::SingleShotConnection);
        m_canvas->requestSnapshot(dir + QStringLiteral("/canvas.png"));
    } else {
        window.save(windowPath);
    }
    if (m_duplex && m_duplex->isVisible()) {
        m_duplex->grab().save(dir + QStringLiteral("/dialog.png"));
    }
}

void MainWindow::showAbout() {
    KAboutApplicationDialog dlg(KAboutData::applicationData(), this);
    dlg.exec();
}

void MainWindow::showDuplexCalibration() {
    if (!m_duplex) {
        m_duplex = new DuplexCalibrationDialog(m_bridge, this);
    }
    m_duplex->refresh();
    m_duplex->show();
    m_duplex->raise();
}

void MainWindow::calibrateScreen() {
    QScreen* screen = m_canvas && m_canvas->screen() ? m_canvas->screen() : this->screen();
    const double dpr = screen ? screen->devicePixelRatio() : 1.0;
    QDialog dlg(this);
    dlg.setWindowTitle(T("Calibrate screen size"));
    auto* layout = new QVBoxLayout(&dlg);
    auto* intro = new QLabel(
        T("Hold a ruler against the screen and measure the bar below. With a correct calibration it is exactly 100 mm long, and 100 % zoom shows the paper in its real size."),
        &dlg);
    intro->setWordWrap(true);
    layout->addWidget(intro);

    const QJsonValue cal = m_state.value(QStringLiteral("screen_px_per_mm"));
    double ppm = kNominalPxPerMm;
    QString detected = T("The monitor reports no size (nominal 96 dpi)");
    if (screen && screen->physicalSize().width() > 10.0) {
        const double phys = screen->geometry().width() / screen->physicalSize().width();
        ppm = phys;
        detected = Tf("Monitor: {name}, {w} × {h} mm ({dpi} dpi)",
                      {{"name", screen->model().isEmpty() ? screen->name() : screen->model()},
                       {"w", QString::number(qRound(screen->physicalSize().width()))},
                       {"h", QString::number(qRound(screen->physicalSize().height()))},
                       {"dpi", QString::number(qRound(phys * dpr * 25.4))}});
    }
    if (cal.isDouble() && cal.toDouble() > 0.5) {
        ppm = cal.toDouble() / dpr;
    }
    auto* bar = new CalibrationBar(ppm, &dlg);
    layout->addWidget(bar);

    auto* row = new QHBoxLayout();
    row->addWidget(new QLabel(T("Measured length:"), &dlg));
    auto* measured = new QDoubleSpinBox(&dlg);
    measured->setRange(20.0, 400.0);
    measured->setDecimals(1);
    measured->setSingleStep(0.5);
    measured->setSuffix(QStringLiteral(" mm"));
    measured->setValue(100.0);
    row->addWidget(measured);
    auto* apply = new QPushButton(T("Apply"), &dlg);
    auto* reset = new QPushButton(T("Reset"), &dlg);
    reset->setToolTip(T("Back to the size reported by the monitor"));
    reset->setEnabled(cal.isDouble());
    row->addWidget(apply);
    row->addWidget(reset);
    row->addStretch(1);
    layout->addLayout(row);
    auto* info = new QLabel(detected, &dlg);
    info->setEnabled(false);
    layout->addWidget(info);
    if (cal.isDouble()) {
        auto* hand = new QLabel(
            Tf("Calibrated by hand: {dpi} dpi", {{"dpi", QString::number(qRound(cal.toDouble() * 25.4))}}), &dlg);
        hand->setEnabled(false);
        layout->addWidget(hand);
    }
    auto* buttons = new QDialogButtonBox(QDialogButtonBox::Close, &dlg);
    connect(buttons, &QDialogButtonBox::rejected, &dlg, &QDialog::reject);
    layout->addWidget(buttons);

    connect(apply, &QPushButton::clicked, &dlg, [&] {
        if (measured->value() > 1.0) {
            const double physical = bar->barLength() * dpr / measured->value();
            m_bridge->op("screen_px_per_mm", QJsonObject{{K("value"), physical}});
            dlg.accept();
        }
    });
    connect(reset, &QPushButton::clicked, &dlg, [&] {
        m_bridge->op("screen_px_per_mm", QJsonObject{{K("value"), QJsonValue()}});
        dlg.accept();
    });
    dlg.exec();
}

} // namespace lumazine
