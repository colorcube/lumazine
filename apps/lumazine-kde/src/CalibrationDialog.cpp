#include "CalibrationDialog.h"

#include <QApplication>
#include <QComboBox>
#include <QDialogButtonBox>
#include <QDoubleSpinBox>
#include <QFileDialog>
#include <QFormLayout>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QLabel>
#include <QPushButton>
#include <QSignalBlocker>
#include <QToolButton>
#include <QTreeWidget>
#include <QVBoxLayout>

namespace lumazine {

namespace {

QDoubleSpinBox* offsetSpin(QWidget* parent, const QString& prefix) {
    auto* s = new QDoubleSpinBox(parent);
    s->setRange(-20.0, 20.0);
    s->setDecimals(1);
    s->setSingleStep(0.1);
    s->setPrefix(prefix);
    s->setSuffix(QStringLiteral(" mm"));
    s->setKeyboardTracking(false);
    return s;
}

} // namespace

DuplexCalibrationDialog::DuplexCalibrationDialog(Bridge* bridge, QWidget* parent)
    : QDialog(parent), m_bridge(bridge), m_paper(new QComboBox(this)), m_printer(new QLabel(this)),
      m_size(new QLabel(this)), m_flip(new QLabel(this)), m_x(offsetSpin(this, QStringLiteral("X "))),
      m_y(offsetSpin(this, QStringLiteral("Y "))), m_side1(new QPushButton(T("Print side 1"), this)),
      m_side2(new QPushButton(T("Print side 2"), this)),
      m_noPrinter(new QLabel(T("Choose a printer for this paper in the Output tab."), this)),
      m_status(new QLabel(this)), m_savedTitle(new QLabel(this)), m_saved(new QTreeWidget(this)) {
    setWindowTitle(T("Duplex calibration"));
    auto* layout = new QVBoxLayout(this);
    auto* intro = new QLabel(T("With manual duplex the back must land exactly on the front. Calibrate once per printer and paper size: the offset is kept in the settings and used by every zine printed on them."),
                             this);
    intro->setWordWrap(true);
    layout->addWidget(intro);

    auto* form = new QFormLayout();
    m_paper->addItem(T("Inner paper"));
    m_paper->addItem(T("Cover paper"));
    form->addRow(T("Paper:"), m_paper);
    form->addRow(T("Printer:"), m_printer);
    form->addRow(T("Paper size:"), m_size);
    auto* flipRow = new QHBoxLayout();
    flipRow->addWidget(m_flip);
    auto* flipHint = new QLabel(T("Set in the Output tab."), this);
    flipHint->setEnabled(false);
    flipRow->addWidget(flipHint);
    flipRow->addStretch(1);
    form->addRow(T("Turn over:"), flipRow);
    auto* offsetRow = new QHBoxLayout();
    offsetRow->addWidget(m_x);
    offsetRow->addWidget(m_y);
    offsetRow->addStretch(1);
    form->addRow(T("Duplex offset:"), offsetRow);
    layout->addLayout(form);

    auto* steps = new QLabel(QStringLiteral("<b>%1</b><br>%2<br>%3<br>%4<br>%5")
                                 .arg(T("Steps").toHtmlEscaped(),
                                      T("1. Print side 1 and let it dry.").toHtmlEscaped(),
                                      T("2. Turn the sheet over as for the back sides and put it back in.").toHtmlEscaped(),
                                      T("3. Print side 2.").toHtmlEscaped(),
                                      T("4. Hold the sheet against the light, read the offset at the centre cross and correct X / Y above. Repeat with a new sheet until the crosses meet.")
                                          .toHtmlEscaped()),
                             this);
    steps->setWordWrap(true);
    layout->addWidget(steps);

    auto* printRow = new QHBoxLayout();
    m_side1->setIcon(QIcon::fromTheme(QStringLiteral("document-print")));
    m_side2->setIcon(QIcon::fromTheme(QStringLiteral("document-print")));
    auto* exportButton = new QPushButton(QIcon::fromTheme(QStringLiteral("document-export")), T("Export as PNG…"), this);
    exportButton->setToolTip(T("Saves both sides as PNG files (inner paper)."));
    printRow->addWidget(m_side1);
    printRow->addWidget(m_side2);
    printRow->addStretch(1);
    printRow->addWidget(exportButton);
    layout->addLayout(printRow);
    QPalette warn = palette();
    warn.setColor(QPalette::WindowText, QColor(220, 80, 60));
    m_noPrinter->setPalette(warn);
    m_noPrinter->setWordWrap(true);
    layout->addWidget(m_noPrinter);
    m_status->setWordWrap(true);
    m_status->setTextInteractionFlags(Qt::TextSelectableByMouse);
    layout->addWidget(m_status);

    QFont bold = m_savedTitle->font();
    bold.setBold(true);
    m_savedTitle->setFont(bold);
    layout->addWidget(m_savedTitle);
    m_saved->setColumnCount(5);
    m_saved->setHeaderLabels({T("Printer:"), T("Paper size:"), QStringLiteral("X"), QStringLiteral("Y"), QString()});
    m_saved->setRootIsDecorated(false);
    m_saved->header()->setSectionResizeMode(QHeaderView::ResizeToContents);
    m_saved->setMinimumHeight(90);
    layout->addWidget(m_saved);

    auto* buttons = new QDialogButtonBox(QDialogButtonBox::Close, this);
    connect(buttons, &QDialogButtonBox::rejected, this, &QDialog::reject);
    layout->addWidget(buttons);

    connect(m_paper, &QComboBox::activated, this,
            [this](int i) { m_bridge->op("calibration.cover", QJsonObject{{K("on"), i == 1}}); });
    auto setOffset = [this] {
        m_bridge->op("calibration.offset", QJsonObject{{K("x"), m_x->value()}, {K("y"), m_y->value()}});
    };
    connect(m_x, &QDoubleSpinBox::valueChanged, this, setOffset);
    connect(m_y, &QDoubleSpinBox::valueChanged, this, setOffset);
    auto print = [this](bool back) {
        QApplication::setOverrideCursor(Qt::WaitCursor);
        m_bridge->op("calibration.print", QJsonObject{{K("back"), back}});
        QApplication::restoreOverrideCursor();
    };
    connect(m_side1, &QPushButton::clicked, this, [print] { print(false); });
    connect(m_side2, &QPushButton::clicked, this, [print] { print(true); });
    connect(exportButton, &QPushButton::clicked, this, [this] {
        const QString dir = QFileDialog::getExistingDirectory(this, T("Export as PNG…"));
        if (!dir.isEmpty()) {
            m_bridge->op("calibration.export", QJsonObject{{K("dir"), dir}});
        }
    });
    connect(m_bridge, &Bridge::changed, this, &DuplexCalibrationDialog::refresh);
    refresh();
    resize(620, sizeHint().height());
}

void DuplexCalibrationDialog::refresh() {
    const QJsonObject vm = m_bridge->queryObject("calibration");
    {
        const QSignalBlocker b(m_paper);
        m_paper->setCurrentIndex(flag(vm, "cover") ? 1 : 0);
        m_paper->setEnabled(flag(vm, "has_cover"));
    }
    m_printer->setText(str(vm, "printer"));
    m_size->setText(str(vm, "paper_size"));
    m_flip->setText(str(vm, "flip"));
    const QJsonArray offset = arr(vm, "offset");
    if (offset.size() == 2) {
        const QSignalBlocker bx(m_x);
        const QSignalBlocker by(m_y);
        m_x->setValue(offset.at(0).toDouble());
        m_y->setValue(offset.at(1).toDouble());
    }
    const bool canPrint = flag(vm, "can_print");
    m_side1->setEnabled(canPrint);
    m_side2->setEnabled(canPrint);
    m_x->setEnabled(canPrint);
    m_y->setEnabled(canPrint);
    m_noPrinter->setVisible(!canPrint);
    const QJsonObject status = obj(vm, "status");
    m_status->setVisible(!status.isEmpty());
    m_status->setText(str(status, "text"));
    QPalette pal = palette();
    if (flag(status, "failed")) {
        pal.setColor(QPalette::WindowText, QColor(220, 80, 60));
    }
    m_status->setPalette(pal);

    const QJsonArray saved = arr(vm, "saved");
    m_savedTitle->setText(Tf("Saved offsets ({count})", {{"count", QString::number(saved.size())}}));
    m_saved->clear();
    for (int i = 0; i < saved.size(); ++i) {
        const QJsonObject s = saved.at(i).toObject();
        const QJsonArray o = arr(s, "offset");
        auto* item = new QTreeWidgetItem(m_saved, {str(s, "printer"), str(s, "paper_size"),
                                                   fmtNum(o.at(0).toDouble(), 1), fmtNum(o.at(1).toDouble(), 1)});
        auto* remove = new QToolButton(m_saved);
        remove->setIcon(QIcon::fromTheme(QStringLiteral("edit-delete")));
        remove->setToolTip(T("Remove"));
        remove->setAutoRaise(true);
        connect(remove, &QToolButton::clicked, this,
                [this, i] { m_bridge->op("calibration.saved", QJsonObject{{K("index"), i}, {K("remove"), true}}); });
        m_saved->setItemWidget(item, 4, remove);
    }
    m_savedTitle->setVisible(!saved.isEmpty());
    m_saved->setVisible(!saved.isEmpty());
}

} // namespace lumazine
