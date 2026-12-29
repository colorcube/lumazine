#include "Panels.h"

#include "TextFormat.h"
#include "common/PrinterPanel.h"
#include "common/Widgets.h"

#include <QApplication>
#include <QJsonDocument>
#include <QCheckBox>
#include <QComboBox>
#include <QDoubleSpinBox>
#include <QFileDialog>
#include <QFileInfo>
#include <QFormLayout>
#include <QGridLayout>
#include <QHBoxLayout>
#include <QLabel>
#include <QLineEdit>
#include <QPainter>
#include <QPushButton>
#include <QSignalBlocker>
#include <QToolButton>
#include <QVBoxLayout>

#include <cmath>

namespace lumazine {

namespace {

QDoubleSpinBox* mmSpin(QWidget* parent, double min, double max, double step = 0.5) {
    auto* s = new QDoubleSpinBox(parent);
    s->setRange(min, max);
    s->setDecimals(1);
    s->setSingleStep(step);
    s->setSuffix(QStringLiteral(" mm"));
    s->setKeyboardTracking(false);
    return s;
}

void setSpin(QDoubleSpinBox* s, double v) {
    if (!s->hasFocus() || std::abs(s->value() - v) > 1e-6) {
        const QSignalBlocker b(s);
        s->setValue(v);
    }
}

QWidget* pair(QWidget* parent, QWidget* a, QWidget* b) {
    auto* w = new QWidget(parent);
    auto* l = new QHBoxLayout(w);
    l->setContentsMargins(0, 0, 0, 0);
    l->addWidget(a);
    l->addWidget(new QLabel(QStringLiteral("×"), w));
    l->addWidget(b);
    l->addStretch(1);
    return w;
}

/// A preview of a page layout: the page with its photo frames (grey) and text frames (violet).
QIcon layoutIcon(const QJsonObject& t, int height, const QPalette& pal) {
    const double aspect = std::clamp(num(t, "aspect", 1.0), 0.3, 3.0);
    const int w = static_cast<int>(std::lround(height * aspect));
    const qreal dpr = qApp->devicePixelRatio();
    QPixmap pm(QSize(w + 2, height + 2) * dpr);
    pm.setDevicePixelRatio(dpr);
    pm.fill(Qt::transparent);
    QPainter p(&pm);
    p.setRenderHint(QPainter::Antialiasing);
    const QRectF page(1, 1, w, height);
    p.fillRect(page, Qt::white);
    p.setPen(QPen(pal.color(QPalette::Mid), 1.0));
    p.drawRect(page);
    if (flag(t, "spread")) {
        p.setPen(QPen(QColor(150, 150, 150), 0.8, Qt::DashLine));
        p.drawLine(QPointF(page.center().x(), page.top()), QPointF(page.center().x(), page.bottom()));
    }
    auto frame = [&](const QJsonValue& v) {
        const QJsonArray r = v.toArray();
        return QRectF(page.left() + r.at(0).toDouble() * w, page.top() + r.at(1).toDouble() * height,
                      r.at(2).toDouble() * w, r.at(3).toDouble() * height);
    };
    p.setPen(Qt::NoPen);
    p.setBrush(QColor(120, 128, 140));
    for (const QJsonValue& v : arr(t, "images")) {
        p.drawRect(frame(v));
    }
    p.setBrush(QColor(195, 130, 255));
    for (const QJsonValue& v : arr(t, "texts")) {
        const QRectF r = frame(v);
        for (double y = r.top() + 1; y < r.bottom() - 0.5; y += 3.0) {
            p.drawRect(QRectF(r.left(), y, r.width(), 1.2));
        }
    }
    return QIcon(pm);
}

} // namespace

// ------------------------------------------------------------------------------- Format

FormatPanel::FormatPanel(Bridge* bridge, QWidget* parent)
    : QWidget(parent), m_bridge(bridge), m_title(new QLineEdit(this)), m_preset(new QComboBox(this)),
      m_sheetW(mmSpin(this, 100, 1000)), m_sheetH(mmSpin(this, 100, 1000)), m_trimW(mmSpin(this, 50, 500)),
      m_trimH(mmSpin(this, 50, 500)), m_bleed(mmSpin(this, 0, 15)), m_printerMargin(mmSpin(this, 0, 20)),
      m_fit(new QLabel(this)), m_fitDetail(new QLabel(this)), m_marks(new QComboBox(this)),
      m_gutter(new QComboBox(this)) {
    auto* layout = new QVBoxLayout(this);
    auto* section = new lumaprint::Section(T("Paper Format & 3-Layer Geometry"), this, true);
    layout->addWidget(section);
    layout->addStretch(1);
    auto* form = new QFormLayout(section->body());
    form->setContentsMargins(0, 0, 0, 0);
    form->addRow(T("Title:"), m_title);
    form->addRow(QString(), m_preset);
    form->addRow(T("1. Sheet:"), pair(this, m_sheetW, m_sheetH));
    form->addRow(T("2. Trim:"), pair(this, m_trimW, m_trimH));
    form->addRow(T("3. Bleed:"), m_bleed);
    form->addRow(T("Printer margin:"), m_printerMargin);
    m_fit->setWordWrap(true);
    m_fitDetail->setWordWrap(true);
    m_fitDetail->setEnabled(false);
    form->addRow(m_fit);
    form->addRow(m_fitDetail);
    form->addRow(T("Marks:"), m_marks);
    form->addRow(T("Gutter rule:"), m_gutter);

    connect(m_title, &QLineEdit::editingFinished, this,
            [this] { m_bridge->op("title", QJsonObject{{K("title"), m_title->text()}}); });
    connect(m_preset, &QComboBox::activated, this, [this](int i) {
        const int index = m_preset->itemData(i).toInt();
        if (index >= 0) {
            m_bridge->op("preset", QJsonObject{{K("index"), index}});
        }
    });
    auto geometry = [this](QDoubleSpinBox* spin, const char* key) {
        connect(spin, &QDoubleSpinBox::valueChanged, this,
                [this, key](double v) { m_bridge->op("geometry", QJsonObject{{K(key), v}}); });
    };
    geometry(m_sheetW, "sheet_w");
    geometry(m_sheetH, "sheet_h");
    geometry(m_trimW, "trim_w");
    geometry(m_trimH, "trim_h");
    geometry(m_bleed, "bleed");
    geometry(m_printerMargin, "printer_margin");
    connect(m_marks, &QComboBox::activated, this,
            [this] { m_bridge->op("mark_mode", QJsonObject{{K("mode"), lumaprint::comboKey(m_marks)}}); });
    connect(m_gutter, &QComboBox::activated, this,
            [this] { m_bridge->op("gutter_rule", QJsonObject{{K("rule"), lumaprint::comboKey(m_gutter)}}); });
    connect(m_bridge, &Bridge::changed, this, &FormatPanel::refresh);
    refresh();
}

void FormatPanel::refresh() {
    const QJsonObject vm = m_bridge->queryObject("format");
    if (!m_title->hasFocus()) {
        m_title->setText(str(vm, "title"));
    }
    {
        const QSignalBlocker b(m_preset);
        m_preset->clear();
        int current = -1;
        const QJsonArray presets = arr(vm, "presets");
        for (int i = 0; i < presets.size(); ++i) {
            m_preset->addItem(str(presets.at(i).toObject(), "label"), i);
            if (flag(presets.at(i).toObject(), "active")) {
                current = i;
            }
        }
        m_preset->addItem(T("Custom"), -1);
        m_preset->setCurrentIndex(current >= 0 ? current : m_preset->count() - 1);
    }
    const QJsonObject g = obj(vm, "geometry");
    setSpin(m_sheetW, num(obj(g, "sheet_size"), "width_mm"));
    setSpin(m_sheetH, num(obj(g, "sheet_size"), "height_mm"));
    setSpin(m_trimW, num(obj(g, "trim_size"), "width_mm"));
    setSpin(m_trimH, num(obj(g, "trim_size"), "height_mm"));
    setSpin(m_bleed, num(g, "bleed_mm"));
    setSpin(m_printerMargin, num(g, "printer_margin_mm"));
    m_fit->setText(str(vm, "fit_text"));
    QPalette pal = palette();
    pal.setColor(QPalette::WindowText, flag(vm, "fits") ? QColor(60, 160, 90) : QColor(220, 80, 60));
    m_fit->setPalette(pal);
    m_fitDetail->setText(str(vm, "fit_detail"));
    m_fitDetail->setVisible(!str(vm, "fit_detail").isEmpty());
    lumaprint::fillCombo(m_marks, arr(vm, "mark_modes"), str(vm, "mark_mode"));
    lumaprint::fillCombo(m_gutter, arr(vm, "gutter_rules"), str(vm, "gutter_rule"));
}

// ------------------------------------------------------------------------------- Layout

LayoutPanel::LayoutPanel(Bridge* bridge, QWidget* parent)
    : QWidget(parent), m_bridge(bridge), m_pageTitle(new QLabel(this)), m_pageGrid(new QWidget(this)),
      m_spreadTitle(new QLabel(T("Spread"), this)), m_spreadGrid(new QWidget(this)), m_outer(mmSpin(this, 0, 80)),
      m_gutter(mmSpin(this, 0, 80)), m_top(mmSpin(this, 0, 80)), m_bottom(mmSpin(this, 0, 80)),
      m_gap(mmSpin(this, 0, 40)) {
    auto* layout = new QVBoxLayout(this);
    auto* layouts = new lumaprint::Section(T("Page layouts"), this, true);
    auto* lb = new QVBoxLayout(layouts->body());
    lb->setContentsMargins(0, 0, 0, 0);
    QFont bold = m_pageTitle->font();
    bold.setBold(true);
    m_pageTitle->setFont(bold);
    m_spreadTitle->setFont(bold);
    auto* hint = new QLabel(T("Click a half of the spread to choose the page."), this);
    hint->setWordWrap(true);
    hint->setEnabled(false);
    lb->addWidget(m_pageTitle);
    lb->addWidget(hint);
    new QGridLayout(m_pageGrid);
    new QGridLayout(m_spreadGrid);
    m_pageGrid->layout()->setContentsMargins(0, 0, 0, 0);
    m_spreadGrid->layout()->setContentsMargins(0, 0, 0, 0);
    lb->addWidget(m_pageGrid);
    lb->addWidget(m_spreadTitle);
    lb->addWidget(m_spreadGrid);
    layout->addWidget(layouts);

    auto* grid = new lumaprint::Section(T("Page & Parametric Grid"), this);
    auto* form = new QFormLayout(grid->body());
    form->setContentsMargins(0, 0, 0, 0);
    form->addRow(T("Outer:"), m_outer);
    form->addRow(T("Gutter:"), m_gutter);
    form->addRow(T("Top:"), m_top);
    form->addRow(T("Bottom:"), m_bottom);
    form->addRow(T("Gap:"), m_gap);
    layout->addWidget(grid);
    auto margin = [this](QDoubleSpinBox* spin, const char* key) {
        connect(spin, &QDoubleSpinBox::valueChanged, this,
                [this, key](double v) { m_bridge->op("margins", QJsonObject{{K(key), v}}); });
    };
    margin(m_outer, "outer_mm");
    margin(m_gutter, "inner_gutter_mm");
    margin(m_top, "top_mm");
    margin(m_bottom, "bottom_mm");
    margin(m_gap, "cell_gap_mm");

    auto* styles = new lumaprint::Section(T("Text styles"), this);
    auto* sl = new QVBoxLayout(styles->body());
    sl->setContentsMargins(0, 0, 0, 0);
    m_styles = new StylesPanel(bridge, styles->body());
    sl->addWidget(m_styles);
    layout->addWidget(styles);
    layout->addStretch(1);
    connect(m_bridge, &Bridge::changed, this, &LayoutPanel::refresh);
    refresh();
}

void LayoutPanel::refresh() {
    const QJsonObject vm = m_bridge->queryObject("layout");
    m_pageTitle->setText(str(vm, "page_title"));
    const QJsonArray templates = arr(vm, "templates");
    const QString key = QString::fromUtf8(QJsonDocument(templates).toJson(QJsonDocument::Compact)) +
                        QString::number(palette().color(QPalette::Mid).rgb());
    if (key != m_templatesKey) {
        m_templatesKey = key;
        for (QWidget* grid : {m_pageGrid, m_spreadGrid}) {
            auto* gl = static_cast<QGridLayout*>(grid->layout());
            while (QLayoutItem* item = gl->takeAt(0)) {
                delete item->widget();
                delete item;
            }
        }
        int pageN = 0;
        int spreadN = 0;
        for (const QJsonValue& v : templates) {
            const QJsonObject t = v.toObject();
            const bool spread = flag(t, "spread");
            QWidget* grid = spread ? m_spreadGrid : m_pageGrid;
            auto* b = new QToolButton(grid);
            const int h = 54;
            b->setIcon(layoutIcon(t, h, palette()));
            b->setIconSize(QSize(static_cast<int>(std::lround(h * num(t, "aspect", 1.0))) + 2, h + 2));
            b->setToolTip(str(t, "name"));
            b->setCheckable(true);
            b->setChecked(flag(t, "selected"));
            b->setAutoRaise(true);
            const QString id = str(t, "id");
            connect(b, &QToolButton::clicked, this, [this, id] { m_bridge->op("template", QJsonObject{{K("id"), id}}); });
            const int cols = spread ? 2 : 4;
            int& n = spread ? spreadN : pageN;
            static_cast<QGridLayout*>(grid->layout())->addWidget(b, n / cols, n % cols);
            ++n;
        }
        m_spreadTitle->setVisible(spreadN > 0);
        m_spreadGrid->setVisible(spreadN > 0);
    }
    const QJsonObject m = obj(vm, "margins");
    setSpin(m_outer, num(m, "outer_mm"));
    setSpin(m_gutter, num(m, "inner_gutter_mm"));
    setSpin(m_top, num(m, "top_mm"));
    setSpin(m_bottom, num(m, "bottom_mm"));
    setSpin(m_gap, num(m, "cell_gap_mm"));
    m_styles->refresh();
}

// ------------------------------------------------------------------------------- Output

OutputPanel::OutputPanel(Bridge* bridge, QWidget* parent) : QWidget(parent), m_bridge(bridge) {
    auto* layout = new QVBoxLayout(this);
    m_inner = buildPaper(false, layout);
    m_separateCover = new QCheckBox(T("Separate cover paper"), this);
    m_separateCover->setToolTip(
        T("The cover sheet is printed on its own paper, with its own printer settings and ICC profile."));
    layout->addWidget(m_separateCover);
    m_cover = buildPaper(true, layout);
    connect(m_separateCover, &QCheckBox::toggled, this,
            [this](bool on) { m_bridge->op("separate_cover", QJsonObject{{K("on"), on}}); });

    auto* duplex = new lumaprint::Section(T("Printer, Paper & Manual Duplex"), this);
    auto* form = new QFormLayout(duplex->body());
    form->setContentsMargins(0, 0, 0, 0);
    m_duplexOffset = new QLabel(this);
    auto* calibrate = new QPushButton(T("Calibrate…"), this);
    calibrate->setToolTip(T("Settings → Duplex calibration: print the calibration sheet and keep the offset per printer and paper size."));
    auto* offsetRow = new QHBoxLayout();
    offsetRow->addWidget(m_duplexOffset);
    offsetRow->addStretch(1);
    offsetRow->addWidget(calibrate);
    form->addRow(T("Duplex offset:"), offsetRow);
    m_flip = new QComboBox(this);
    m_flip->addItem(T("Short Edge"), K("ShortEdge"));
    m_flip->addItem(T("Long Edge (180°)"), K("LongEdge"));
    form->addRow(T("Turn over:"), m_flip);
    m_reverse = new QCheckBox(T("Reverse back pass order"), this);
    form->addRow(m_reverse);
    m_passes = new QWidget(this);
    m_passLayout = new QVBoxLayout(m_passes);
    m_passLayout->setContentsMargins(0, 0, 0, 0);
    form->addRow(m_passes);
    m_status = new QLabel(this);
    m_status->setWordWrap(true);
    m_status->setTextInteractionFlags(Qt::TextSelectableByMouse);
    form->addRow(m_status);
    layout->addWidget(duplex);

    auto* exportSection = new lumaprint::Section(T("Export & Print-on-Demand (PDF)"), this);
    auto* el = new QVBoxLayout(exportSection->body());
    el->setContentsMargins(0, 0, 0, 0);
    auto* exportButton = new QPushButton(QIcon::fromTheme(QStringLiteral("document-export")),
                                         T("Export all sheets as PNG…"), this);
    el->addWidget(exportButton, 0, Qt::AlignLeft);
    layout->addWidget(exportSection);
    layout->addStretch(1);

    connect(calibrate, &QPushButton::clicked, this, &OutputPanel::calibrateRequested);
    connect(exportButton, &QPushButton::clicked, this, &OutputPanel::exportRequested);
    connect(m_flip, &QComboBox::activated, this,
            [this] { m_bridge->op("duplex_flip", QJsonObject{{K("flip"), m_flip->currentData().toString()}}); });
    connect(m_reverse, &QCheckBox::toggled, this,
            [this](bool on) { m_bridge->op("reverse_back", QJsonObject{{K("on"), on}}); });
    connect(m_bridge, &Bridge::changed, this, &OutputPanel::refresh);
    refresh();
}

OutputPanel::PaperUi OutputPanel::buildPaper(bool cover, QVBoxLayout* into) {
    PaperUi ui;
    ui.section = new lumaprint::Section(cover ? T("Cover paper") : T("Paper"), this, !cover);
    auto* l = new QVBoxLayout(ui.section->body());
    l->setContentsMargins(0, 0, 0, 0);
    const char* prefix = cover ? "printer.cover" : "printer.inner";
    lumaprint::PrinterPanelBackend backend;
    backend.query = [this, prefix] { return m_bridge->queryObject(prefix); };
    backend.op = [this, prefix](const QString& name, const QJsonObject& args) {
        const QByteArray full = QByteArray(prefix) + '.' + name.toLatin1();
        return m_bridge->op(full.constData(), args).toObject();
    };
    ui.printer = new lumaprint::PrinterPanel(backend, lumaprint::PrinterPanel::Printer, ui.section->body());
    l->addWidget(ui.printer);
    auto* form = new QFormLayout();
    form->setContentsMargins(0, 0, 0, 0);
    ui.icc = new QLabel(ui.section->body());
    ui.icc->setWordWrap(true);
    ui.chooseIcc = new QPushButton(T("Choose ICC profile…"), ui.section->body());
    ui.clearIcc = new QPushButton(T("Remove"), ui.section->body());
    auto* iccRow = new QHBoxLayout();
    iccRow->addWidget(ui.chooseIcc);
    iccRow->addWidget(ui.clearIcc);
    iccRow->addStretch(1);
    form->addRow(T("ICC profile:"), ui.icc);
    form->addRow(QString(), iccRow);
    ui.intent = new QComboBox(ui.section->body());
    form->addRow(T("Rendering intent:"), ui.intent);
    l->addLayout(form);
    into->addWidget(ui.section);

    const char* paperOp = cover ? "paper.cover" : "paper.inner";
    connect(ui.chooseIcc, &QPushButton::clicked, this, [this, paperOp] {
        const QString file = QFileDialog::getOpenFileName(this, T("Choose ICC profile…"), QString(),
                                                          QStringLiteral("ICC (*.icc *.icm *.ICC *.ICM)"));
        if (!file.isEmpty()) {
            m_bridge->op(paperOp, QJsonObject{{K("icc"), file}});
        }
    });
    connect(ui.clearIcc, &QPushButton::clicked, this,
            [this, paperOp] { m_bridge->op(paperOp, QJsonObject{{K("icc"), QJsonValue()}}); });
    QComboBox* intent = ui.intent;
    connect(ui.intent, &QComboBox::activated, this, [this, paperOp, intent] {
        m_bridge->op(paperOp, QJsonObject{{K("intent"), lumaprint::comboKey(intent)}});
    });
    return ui;
}

void OutputPanel::refreshPaper(PaperUi& ui, const QJsonObject& vm) {
    ui.printer->refresh();
    const bool hasIcc = vm.value(QStringLiteral("icc")).isString();
    ui.icc->setText(str(vm, "icc_label"));
    ui.icc->setToolTip(hasIcc ? str(vm, "icc") : T("No ICC profile: the driver manages colour"));
    ui.clearIcc->setEnabled(hasIcc);
    lumaprint::fillCombo(ui.intent, arr(vm, "intents"), str(vm, "intent"));
}

void OutputPanel::refresh() {
    const QJsonObject vm = m_bridge->queryObject("output");
    m_inner.section->setTitle(str(vm, "inner_title"));
    refreshPaper(m_inner, obj(vm, "inner"));
    const bool cover = vm.value(QStringLiteral("cover")).isObject();
    {
        const QSignalBlocker b(m_separateCover);
        m_separateCover->setChecked(cover);
    }
    m_cover.section->setVisible(cover);
    if (cover) {
        refreshPaper(m_cover, obj(vm, "cover"));
    }
    m_duplexOffset->setText(str(vm, "duplex_offset"));
    {
        const QSignalBlocker b(m_flip);
        m_flip->setCurrentIndex(str(vm, "duplex_flip") == QStringLiteral("LongEdge") ? 1 : 0);
    }
    {
        const QSignalBlocker b(m_reverse);
        m_reverse->setChecked(flag(vm, "reverse_back"));
    }
    const QJsonArray passes = arr(vm, "passes");
    const QString key = QString::fromUtf8(QJsonDocument(passes).toJson(QJsonDocument::Compact));
    if (key != m_passKey) {
        m_passKey = key;
        while (QLayoutItem* item = m_passLayout->takeAt(0)) {
            delete item->widget();
            delete item;
        }
        for (const QJsonValue& v : passes) {
            const QJsonObject p = v.toObject();
            auto* b = new QPushButton(QIcon::fromTheme(QStringLiteral("document-print")), str(p, "label"), m_passes);
            b->setStyleSheet(QStringLiteral("text-align: left; padding: 4px 8px;"));
            const QString kind = str(p, "kind");
            connect(b, &QPushButton::clicked, this, [this, kind] {
                QApplication::setOverrideCursor(Qt::WaitCursor);
                m_bridge->op("print_pass", QJsonObject{{K("kind"), kind}});
                QApplication::restoreOverrideCursor();
            });
            m_passLayout->addWidget(b);
        }
    }
    const QJsonObject status = obj(vm, "status");
    m_status->setVisible(!status.isEmpty());
    m_status->setText(str(status, "text"));
    QPalette pal = palette();
    if (flag(status, "failed")) {
        pal.setColor(QPalette::WindowText, QColor(220, 80, 60));
    }
    m_status->setPalette(pal);
}

} // namespace lumazine
