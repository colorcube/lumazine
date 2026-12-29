// Main window of lumazine-kde: menus and toolbar (KXmlGui, lumazine-kdeui.rc), the canvas with
// the action strip above it, the docks (image pool, sheet list, settings) and the status bar.
#pragma once

#include "Bridge.h"

#include <KXmlGuiWindow>

#include <QColorSpace>
#include <QJsonObject>
#include <QTimer>

#include <functional>

namespace lumaprint {
class WorkArea;
}

class KActionMenu;
class KSelectAction;
class KToggleAction;
class QAction;
class QComboBox;
class QDockWidget;
class QLabel;
class QTabWidget;

namespace lumazine {

class ActionStrip;
class PhotoZoom;
class CanvasWindow;
class DuplexCalibrationDialog;
class FormatPanel;
class LayoutPanel;
class OutputPanel;
class PoolDock;
class SpreadsDock;

class MainWindow : public KXmlGuiWindow {
    Q_OBJECT
public:
    MainWindow(bool persistSettings, const QStringList& initialPaths, QWidget* parent = nullptr);
    ~MainWindow() override;

    /// Developer aid: adds the photos at `path` (file or folder), distributes them and shows
    /// `scene` (spread, sheets, text, image, format, output, calibration).
    void demo(const QString& path, const QString& scene);
    /// Saves window.png, canvas.png and canvas-pos.txt into `dir`.
    void saveSnapshot(const QString& dir);

protected:
    void closeEvent(QCloseEvent* event) override;
    bool eventFilter(QObject* watched, QEvent* event) override;
    bool event(QEvent* event) override;
    void dragEnterEvent(QDragEnterEvent* event) override;
    void dropEvent(QDropEvent* event) override;
    void saveNewToolbarConfig() override;

private:
    void setupDocks();
    void setupActions();
    void createCanvas();
    void onSurfaceColorSpace(const QColorSpace& applied);
    void updateScreenScale();
    void applyContainerTitles();
    void setupWorkAreaBars();
    void refresh();
    void refreshZoom();
    void refreshRecent();
    void showNotice(bool error, const QString& text);

    // files
    /// Runs `then` once unsaved changes are saved or may be dropped (asks first).
    void whenDiscarded(const std::function<void()>& then);
    void newProject();
    void openProject();
    void openPath(const QString& path);
    bool saveProject(bool saveAs);
    void addImages();
    void importPaths(const QStringList& paths, int spread = -1, qint64 slot = -1);
    void exportSheets();
    void showPrint();

    // canvas
    void startCanvasDrag(const QJsonObject& payload);
    void showCanvasContextMenu(const QJsonValue& context, const QPoint& globalPos);
    void forwardKey(QKeyEvent* event);
    void fillImageMenu(QMenu* menu);

    // dialogs
    void calibrateScreen();
    void showDuplexCalibration();
    void showAbout();

    Bridge* m_bridge;
    QJsonObject m_state;
    QJsonObject m_probe;
    bool m_refreshing = false;
    bool m_refreshAgain = false;

    lumaprint::WorkArea* m_workArea = nullptr;
    ActionStrip* m_strip = nullptr;
    PhotoZoom* m_photoZoom = nullptr;
    CanvasWindow* m_canvas = nullptr;
    QWidget* m_container = nullptr;
    QString m_surfaceKey;

    PoolDock* m_pool = nullptr;
    SpreadsDock* m_spreads = nullptr;
    QDockWidget* m_poolDock = nullptr;
    QDockWidget* m_spreadsDock = nullptr;
    QDockWidget* m_settingsDock = nullptr;
    QTabWidget* m_settingsTabs = nullptr;
    FormatPanel* m_format = nullptr;
    LayoutPanel* m_layout = nullptr;
    OutputPanel* m_output = nullptr;
    DuplexCalibrationDialog* m_duplex = nullptr;

    QAction* m_undo = nullptr;
    QAction* m_redo = nullptr;
    QAction* m_delete = nullptr;
    QAction* m_spreadView = nullptr;
    QAction* m_sheetsView = nullptr;
    KToggleAction* m_guides = nullptr;
    KToggleAction* m_grid = nullptr;
    KToggleAction* m_rulers = nullptr;
    KToggleAction* m_softproof = nullptr;
    KToggleAction* m_paperWhite = nullptr;
    KToggleAction* m_gamut = nullptr;
    KSelectAction* m_light = nullptr;
    KSelectAction* m_gridStyle = nullptr;
    KSelectAction* m_backdrop = nullptr;
    KSelectAction* m_defaultFit = nullptr;
    KActionMenu* m_recent = nullptr;
    QAction* m_removePages = nullptr;
    QAction* m_fit = nullptr;
    QAction* m_fill = nullptr;
    KActionMenu* m_alignMenu = nullptr;
    QList<QAction*> m_alignActions;
    QList<QAction*> m_imageActions;
    KActionMenu* m_allImages = nullptr;
    QAction* m_displayStatus = nullptr;
    QComboBox* m_zoomCombo = nullptr;

    QLabel* m_spaceLabel = nullptr;
    QLabel* m_zoomLabel = nullptr;
    QLabel* m_hint = nullptr;
    QString m_noticeText;
    bool m_noticeError = false;
    QTimer m_noticeTimer;
    QTimer* m_dragLeaveDelay = nullptr;
    QTimer m_autosave;
};

} // namespace lumazine
