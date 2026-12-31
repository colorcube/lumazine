// lumazine-kde: the native KDE / Qt Widgets shell of LumaZine. The project model, the commands
// and the rendering live in Rust (lumazine-ffi); this program is the GUI.
#include "Bridge.h"
#include "MainWindow.h"

#include "common/ColorSchemes.h"
#include "common/Widgets.h"

#include <KAboutData>
#include <KLocalizedString>

#include <QApplication>
#include <QCommandLineParser>
#include <QDir>
#include <QElapsedTimer>
#include <QFileInfo>
#include <QIcon>
#include <QTimer>

#include <memory>

int main(int argc, char** argv) {
    // LumaPrint's colour schemes (made from the egui themes) sit in <prefix>/share/lumazine-kde.
    lumaprint::addOwnColorSchemes("lumazine-kde");
    lumaprint::setTranslator(&lumazine::translateWithFfi);
    lumaprint::setPayloadMimeType(QStringLiteral("application/x-lumazine-payload"));
    // The canvas is a QOpenGLWindow of its own; sharing contexts keeps it working when the
    // window container is re-created (another monitor colour space).
    QCoreApplication::setAttribute(Qt::AA_ShareOpenGLContexts);
    // Keeps the docks non-native next to the native canvas (dock drags on Wayland).
    QCoreApplication::setAttribute(Qt::AA_DontCreateNativeWidgetSiblings);
    QApplication app(argc, argv);

    KLocalizedString::setApplicationDomain(QByteArrayLiteral("lumazine-kde"));
    char* rawVersion = lz_version();
    const QString version = rawVersion ? QString::fromUtf8(rawVersion) : QStringLiteral(LUMAZINE_VERSION);
    lz_string_free(rawVersion);
    KAboutData about(QStringLiteral("lumazine-kde"), QStringLiteral("LumaZine"), version,
                     QStringLiteral("Photo zine & booklet studio"), KAboutLicense::GPL_V3,
                     QStringLiteral("© 2026 René Fritz"));
    about.setLicense(KAboutLicense::GPL_V3, KAboutLicense::OrLaterVersions);
    about.addAuthor(QStringLiteral("René Fritz"));
    about.setDesktopFileName(QStringLiteral("de.colorcube.lumazine-kde"));
    KAboutData::setApplicationData(about);
    lumaprint::takeOverRenamedColorScheme();
    QApplication::setWindowIcon(
        QIcon::fromTheme(QStringLiteral("de.colorcube.lumazine-kde"), QIcon(QStringLiteral(":/icons/lumazine.svg"))));

    QCommandLineParser parser;
    about.setupCommandLine(&parser);
    parser.addPositionalArgument(QStringLiteral("paths"), lumaprint::T("Project file, or photos and folders to add"),
                                 QStringLiteral("[paths…]"));
    parser.process(app);
    about.processCommandLine(&parser);

    QStringList paths;
    for (const QString& p : parser.positionalArguments()) {
        paths.append(QDir::current().absoluteFilePath(p));
    }

    // Developer aids for checks without a person at the screen: LUMAZINE_KDE_DEMO=<image or
    // folder> adds the photos and distributes them (LUMAZINE_KDE_SCENE: which view, see
    // MainWindow::demo); LUMAZINE_KDE_SNAPSHOT=<dir> saves
    // window.png/canvas.png and quits. Neither saves settings.
    const QString demo = qEnvironmentVariable("LUMAZINE_KDE_DEMO");
    const QString snapshotDir = qEnvironmentVariable("LUMAZINE_KDE_SNAPSHOT");
    const bool persist = demo.isEmpty() && snapshotDir.isEmpty();

    auto* window = new lumazine::MainWindow(persist, paths);
    window->setAttribute(Qt::WA_DeleteOnClose);
    window->show();

    if (!demo.isEmpty()) {
        window->demo(QDir::current().absoluteFilePath(demo), qEnvironmentVariable("LUMAZINE_KDE_SCENE"));
    }
    if (!snapshotDir.isEmpty()) {
        QTimer::singleShot(4000, window, [window, snapshotDir] {
            window->saveSnapshot(snapshotDir);
            // Quits once the window picture with the canvas is saved (at most 20 s), without the
            // discard question.
            auto* poll = new QTimer(qApp);
            auto started = std::make_shared<QElapsedTimer>();
            started->start();
            QObject::connect(poll, &QTimer::timeout, qApp, [snapshotDir, started] {
                if (QFileInfo::exists(snapshotDir + QStringLiteral("/window.png")) || started->elapsed() > 20000) {
                    QTimer::singleShot(300, qApp, [] { QCoreApplication::exit(0); });
                }
            });
            poll->start(200);
        });
    }
    return app.exec();
}
