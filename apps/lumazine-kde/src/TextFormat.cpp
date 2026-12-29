#include "TextFormat.h"

#include "common/Widgets.h"

#include <QAction>
#include <QJsonDocument>
#include <QScopedValueRollback>
#include <QButtonGroup>
#include <QComboBox>
#include <QCompleter>
#include <QDoubleSpinBox>
#include <QFormLayout>
#include <QFrame>
#include <QIcon>
#include <QHBoxLayout>
#include <QLabel>
#include <QLineEdit>
#include <QListWidget>
#include <QMenu>
#include <QPushButton>
#include <QSignalBlocker>
#include <QSlider>
#include <QStackedWidget>
#include <QStandardItemModel>
#include <QStyle>
#include <QToolButton>
#include <QVBoxLayout>

#include <cmath>

namespace lumazine {

namespace {

QToolButton* toggleButton(const char* icon, const QString& tip, QWidget* parent) {
    auto* b = new QToolButton(parent);
    b->setIcon(QIcon::fromTheme(QString::fromLatin1(icon)));
    b->setToolTip(tip);
    b->setCheckable(true);
    b->setAutoRaise(true);
    return b;
}

/// Three exclusive buttons for an alignment; ids 0, 1, 2.
QButtonGroup* alignButtons(QHBoxLayout* row, QWidget* parent, const char* const icons[3], const QString tips[3]) {
    auto* group = new QButtonGroup(parent);
    group->setExclusive(true);
    for (int i = 0; i < 3; ++i) {
        QToolButton* b = toggleButton(icons[i], tips[i], parent);
        group->addButton(b, i);
        row->addWidget(b);
    }
    return group;
}

const char* const kHorizontal[3] = {"Left", "Center", "Right"};
const char* const kVertical[3] = {"Start", "Center", "End"};

int indexOf(const char* const keys[3], const QString& key) {
    for (int i = 0; i < 3; ++i) {
        if (key == QLatin1String(keys[i])) {
            return i;
        }
    }
    return 0;
}

} // namespace

// ------------------------------------------------------------------------------- FontCombo

FontCombo::FontCombo(Bridge* bridge, QWidget* parent) : QWidget(parent), m_bridge(bridge), m_combo(new QComboBox(this)) {
    auto* l = new QHBoxLayout(this);
    l->setContentsMargins(0, 0, 0, 0);
    l->addWidget(m_combo);
    m_combo->setEditable(true);
    m_combo->setInsertPolicy(QComboBox::NoInsert);
    m_combo->setMaxVisibleItems(24);
    m_combo->setMinimumContentsLength(14);
    m_combo->setSizeAdjustPolicy(QComboBox::AdjustToMinimumContentsLengthWithIcon);
    m_combo->lineEdit()->setPlaceholderText(T("Search font…"));
    m_combo->completer()->setFilterMode(Qt::MatchContains);
    m_combo->completer()->setCompletionMode(QCompleter::PopupCompletion);
    m_combo->setToolTip(T("Font"));
    connect(m_combo, &QComboBox::activated, this, [this](int index) {
        const QString family = m_combo->itemData(index).toString();
        if (!family.isEmpty() && family != m_family) {
            emit familyChosen(family);
        }
    });
    fill();
}

void FontCombo::fill() {
    const QSignalBlocker block(m_combo);
    m_combo->clear();
    const QJsonObject fonts = m_bridge->queryObject("fonts");
    auto* model = qobject_cast<QStandardItemModel*>(m_combo->model());
    auto heading = [this, model](const QString& text) {
        m_combo->addItem(text);
        if (model) {
            QStandardItem* item = model->item(m_combo->count() - 1);
            item->setFlags(Qt::NoItemFlags);
            QFont f = item->font();
            f.setBold(true);
            item->setFont(f);
        }
    };
    const QJsonArray recent = arr(fonts, "recent");
    if (!recent.isEmpty()) {
        heading(str(fonts, "recent_heading"));
        for (const QJsonValue& v : recent) {
            m_combo->addItem(str(v.toObject(), "label"), str(v.toObject(), "family"));
        }
        m_combo->insertSeparator(m_combo->count());
        heading(str(fonts, "all_heading"));
    }
    for (const QJsonValue& v : arr(fonts, "all")) {
        m_combo->addItem(str(v.toObject(), "label"), str(v.toObject(), "family"));
    }
}

void FontCombo::setFamily(const QString& family, const QString& label) {
    if (family != m_family) {
        m_family = family;
        fill(); // the recently used fonts changed
    }
    const QSignalBlocker block(m_combo);
    const int i = m_combo->findData(family);
    if (i >= 0) {
        m_combo->setCurrentIndex(i);
    }
    m_combo->setEditText(label);
}

// ------------------------------------------------------------------------------- FormatControls

FormatControls::FormatControls(Bridge* bridge, bool compact, QWidget* parent)
    : QWidget(parent), m_compact(compact), m_font(new FontCombo(bridge, this)), m_weight(new QComboBox(this)),
      m_bold(toggleButton("format-text-bold", T("Bold"), this)),
      m_italic(toggleButton("format-text-italic", T("Italic"), this)), m_size(new QDoubleSpinBox(this)),
      m_fit(toggleButton("zoom-fit-best", T("Fit to frame: the largest font size at which the text fits"), this)),
      m_color(new lumaprint::ColorButton(this)) {
    m_weight->setToolTip(T("Font weight"));
    m_size->setRange(4.0, 400.0);
    m_size->setDecimals(1);
    m_size->setSingleStep(0.5);
    m_size->setSuffix(QStringLiteral(" pt"));
    m_size->setKeyboardTracking(false);
    m_size->setToolTip(T("Font size"));
    m_color->setToolTip(T("Text color"));

    const char* const hIcons[3] = {"format-justify-left", "format-justify-center", "format-justify-right"};
    const QString hTips[3] = {T("Align left"), T("Center"), T("Align right")};
    const char* const vIcons[3] = {"align-vertical-top", "align-vertical-center", "align-vertical-bottom"};
    const QString vTips[3] = {T("Top"), T("Middle"), T("Bottom")};

    auto* fontStyle = new QHBoxLayout();
    fontStyle->setSpacing(2);
    fontStyle->addWidget(m_weight, 1);
    fontStyle->addWidget(m_bold);
    fontStyle->addWidget(m_italic);
    auto* size = new QHBoxLayout();
    size->setSpacing(2);
    size->addWidget(m_size);
    size->addWidget(m_fit);
    auto* align = new QHBoxLayout();
    align->setSpacing(0);
    m_align = alignButtons(align, this, hIcons, hTips);

    if (compact) {
        auto* row = new QHBoxLayout(this);
        row->setContentsMargins(0, 0, 0, 0);
        row->setSpacing(6);
        row->addWidget(m_font);
        row->addLayout(fontStyle);
        row->addLayout(size);
        row->addLayout(align);
        row->addWidget(m_color);
    } else {
        m_stretch = new QComboBox(this);
        m_stretch->setToolTip(T("Font width"));
        fontStyle->insertWidget(1, m_stretch, 1);
        auto* valign = new QHBoxLayout();
        valign->setSpacing(0);
        m_valign = alignButtons(valign, this, vIcons, vTips);
        valign->addStretch(1);
        align->addStretch(1);
        m_lineSpacing = new QDoubleSpinBox(this);
        m_lineSpacing->setRange(0.6, 4.0);
        m_lineSpacing->setDecimals(2);
        m_lineSpacing->setSingleStep(0.05);
        m_lineSpacing->setSuffix(QStringLiteral(" ×"));
        m_lineSpacing->setKeyboardTracking(false);
        m_lineSpacing->setToolTip(T("Line distance as a multiple of the font size (1.2 is normal)"));
        m_paragraphSpacing = new QDoubleSpinBox(this);
        m_paragraphSpacing->setRange(0.0, 4.0);
        m_paragraphSpacing->setDecimals(2);
        m_paragraphSpacing->setSingleStep(0.1);
        m_paragraphSpacing->setSuffix(QLatin1Char(' ') + T("lines"));
        m_paragraphSpacing->setKeyboardTracking(false);
        m_paragraphSpacing->setToolTip(T("Extra space after each paragraph, in lines"));
        auto* colorRow = new QHBoxLayout();
        colorRow->addWidget(m_color);
        colorRow->addStretch(1);
        size->addStretch(1);

        auto* form = new QFormLayout(this);
        form->setContentsMargins(0, 0, 0, 0);
        form->addRow(T("Font:"), m_font);
        form->addRow(T("Font style:"), fontStyle);
        form->addRow(T("Font size:"), size);
        form->addRow(T("Line spacing:"), m_lineSpacing);
        form->addRow(T("Paragraph spacing:"), m_paragraphSpacing);
        form->addRow(T("Alignment:"), align);
        form->addRow(T("Vertical position:"), valign);
        form->addRow(T("Color:"), colorRow);

        connect(m_stretch, &QComboBox::activated, this, [this](int i) {
            emit changeRequested(QJsonObject{
                {K("cut"), QJsonObject{{K("stretch"), m_stretch->itemData(i).toInt()}}}});
        });
        connect(m_valign, &QButtonGroup::idClicked, this,
                [this](int id) { patch("v_align", QString::fromLatin1(kVertical[std::clamp(id, 0, 2)])); });
        connect(m_lineSpacing, &QDoubleSpinBox::valueChanged, this, [this](double v) {
            if (!m_setting) {
                patch("line_spacing", v);
            }
        });
        connect(m_paragraphSpacing, &QDoubleSpinBox::valueChanged, this, [this](double v) {
            if (!m_setting) {
                patch("paragraph_spacing", v);
            }
        });
    }

    connect(m_font, &FontCombo::familyChosen, this, [this](const QString& f) { patch("font_family", f); });
    connect(m_weight, &QComboBox::activated, this, [this](int i) {
        emit changeRequested(QJsonObject{{K("cut"), QJsonObject{{K("weight"), m_weight->itemData(i).toInt()}}}});
    });
    connect(m_bold, &QToolButton::clicked, this, [this] { emit changeRequested(QJsonObject{{K("bold"), true}}); });
    connect(m_italic, &QToolButton::clicked, this,
            [this] { emit changeRequested(QJsonObject{{K("italic"), true}}); });
    connect(m_size, &QDoubleSpinBox::valueChanged, this, [this](double v) {
        if (!m_setting) {
            patch("font_size_pt", v);
        }
    });
    connect(m_fit, &QToolButton::clicked, this, [this](bool on) {
        QJsonObject p{{K("auto_fit"), on}};
        // Leaving "fit to frame" keeps the size it gave.
        const QJsonValue fitted = m_format.value(QStringLiteral("fitted_size_pt"));
        if (!on && fitted.isDouble()) {
            p.insert(K("font_size_pt"), fitted.toDouble());
        }
        emit changeRequested(QJsonObject{{K("patch"), p}});
    });
    connect(m_align, &QButtonGroup::idClicked, this,
            [this](int id) { patch("align", QString::fromLatin1(kHorizontal[std::clamp(id, 0, 2)])); });
    connect(m_color, &lumaprint::ColorButton::colorPicked, this,
            [this](const QColor& c) { patch("color", lumaprint::colorToJson(c)); });
}

void FormatControls::patch(const char* key, const QJsonValue& value) {
    emit changeRequested(QJsonObject{{K("patch"), QJsonObject{{K(key), value}}}});
}

void FormatControls::setFormat(const QJsonObject& vm) {
    m_format = vm;
    const QScopedValueRollback guard(m_setting, true);
    const QJsonObject f = obj(vm, "format");
    m_font->setFamily(str(f, "font_family"), str(vm, "family_label"));
    {
        const QSignalBlocker b(m_weight);
        m_weight->clear();
        for (const QJsonValue& w : arr(vm, "weights")) {
            m_weight->addItem(str(w.toObject(), "name"), w.toObject().value(QStringLiteral("weight")).toInt());
        }
        m_weight->setCurrentIndex(m_weight->findData(vm.value(QStringLiteral("weight")).toInt()));
        m_weight->setEnabled(m_weight->count() > 1);
    }
    if (m_stretch) {
        const QSignalBlocker b(m_stretch);
        m_stretch->clear();
        for (const QJsonValue& s : arr(vm, "stretches")) {
            m_stretch->addItem(str(s.toObject(), "label"), s.toObject().value(QStringLiteral("stretch")).toInt());
        }
        m_stretch->setCurrentIndex(m_stretch->findData(vm.value(QStringLiteral("stretch")).toInt()));
        m_stretch->setVisible(m_stretch->count() > 1);
    }
    const QJsonObject bold = obj(vm, "bold");
    const QJsonObject italic = obj(vm, "italic");
    m_bold->setChecked(flag(bold, "on"));
    m_bold->setEnabled(flag(bold, "enabled"));
    m_italic->setChecked(flag(italic, "on"));
    m_italic->setEnabled(flag(italic, "enabled"));
    const bool autoFit = flag(f, "auto_fit");
    const QJsonValue fitted = vm.value(QStringLiteral("fitted_size_pt"));
    {
        const QSignalBlocker b(m_size);
        m_size->setValue(autoFit && fitted.isDouble() ? fitted.toDouble() : num(f, "font_size_pt", 10.0));
        m_size->setEnabled(!autoFit);
    }
    m_fit->setChecked(autoFit);
    m_align->button(indexOf(kHorizontal, str(f, "align")))->setChecked(true);
    if (m_valign) {
        m_valign->button(indexOf(kVertical, str(f, "v_align")))->setChecked(true);
    }
    if (m_lineSpacing) {
        const QSignalBlocker b1(m_lineSpacing);
        const QSignalBlocker b2(m_paragraphSpacing);
        m_lineSpacing->setValue(num(f, "line_spacing", 1.2));
        m_paragraphSpacing->setValue(num(f, "paragraph_spacing", 0.0));
    }
    m_color->setColor(lumaprint::colorFromJson(f.value(QStringLiteral("color"))));
}

// ------------------------------------------------------------------------------- ActionStrip

PhotoZoom::PhotoZoom(Bridge* bridge, QWidget* parent)
    : QWidget(parent), m_bridge(bridge), m_label(new QLabel(T("Zoom:"), this)), m_icon(new QLabel(this)),
      m_zoom(new QSlider(Qt::Horizontal, this)) {
    const int iconSize = style()->pixelMetric(QStyle::PM_SmallIconSize, nullptr, this);
    m_icon->setPixmap(QIcon::fromTheme(QStringLiteral("zoom-in")).pixmap(iconSize, iconSize));
    m_icon->setToolTip(T("Zoom"));
    auto* row = new QBoxLayout(QBoxLayout::LeftToRight, this);
    row->setContentsMargins(6, 0, 6, 0);
    row->addWidget(m_label);
    row->addWidget(m_icon);
    row->addWidget(m_zoom);
    // Spare room of the bar goes after the slider: label and slider stay together at the start.
    row->addStretch(1);
    m_zoom->setRange(100, 800);
    m_zoom->setToolTip(T("Image section: zoom into the photo (Shift + wheel on the frame)"));
    setOrientation(Qt::Horizontal);
    lumaprint::groupSliderUndo(
        m_zoom, [this] { m_bridge->op("gesture.begin"); }, [this] { m_bridge->op("gesture.end"); });
    connect(m_zoom, &QSlider::valueChanged, this, [this](int v) {
        m_bridge->op("image", QJsonObject{{K("action"), K("section")},
                                          {K("zoom"), v / 100.0},
                                          {K("pan_x"), num(m_photo, "pan_x")},
                                          {K("pan_y"), num(m_photo, "pan_y")}});
    });
}

void PhotoZoom::setOrientation(Qt::Orientation orientation) {
    const bool horizontal = orientation == Qt::Horizontal;
    auto* box = static_cast<QBoxLayout*>(layout());
    box->setDirection(horizontal ? QBoxLayout::LeftToRight : QBoxLayout::TopToBottom);
    box->setContentsMargins(horizontal ? 6 : 0, horizontal ? 0 : 6, horizontal ? 6 : 0, horizontal ? 0 : 6);
    // Centred across the bar: vertically in a lying bar, horizontally in a standing one.
    const Qt::Alignment across = horizontal ? Qt::AlignVCenter : Qt::AlignHCenter;
    box->setAlignment(m_label, across);
    box->setAlignment(m_icon, across);
    box->setAlignment(m_zoom, across);
    m_label->setVisible(horizontal);
    m_icon->setVisible(!horizontal);
    m_zoom->setOrientation(orientation);
    m_zoom->setMinimumSize(horizontal ? QSize(140, 0) : QSize(0, 120));
    m_zoom->setMaximumSize(horizontal ? QSize(180, QWIDGETSIZE_MAX) : QSize(QWIDGETSIZE_MAX, 180));
}

void PhotoZoom::refresh(const QJsonObject& state) {
    const bool spread = str(state, "mode") != QStringLiteral("Sheets");
    m_photo = spread ? obj(state, "photo") : QJsonObject();
    setEnabled(!m_photo.isEmpty());
    if (!m_photo.isEmpty()) {
        const QSignalBlocker b(m_zoom);
        m_zoom->setValue(qRound(num(m_photo, "zoom", 1.0) * 100.0));
    }
}

ActionStrip::ActionStrip(Bridge* bridge, QWidget* parent)
    : QWidget(parent), m_bridge(bridge), m_stack(new QStackedWidget(this)) {
    auto* outer = new QHBoxLayout(this);
    outer->setContentsMargins(4, 0, 4, 0);
    outer->addWidget(m_stack);

    // 0: text format (disabled while no text frame is edited)
    auto* text = new QWidget(m_stack);
    m_text = text;
    auto* textRow = new QHBoxLayout(text);
    textRow->setContentsMargins(0, 0, 0, 0);
    textRow->setSpacing(10);
    m_style = new QToolButton(text);
    m_style->setPopupMode(QToolButton::InstantPopup);
    m_style->setToolButtonStyle(Qt::ToolButtonTextOnly);
    m_style->setMinimumWidth(120);
    m_style->setMenu(new QMenu(m_style));
    textRow->addWidget(m_style);
    m_controls = new FormatControls(m_bridge, true, text);
    textRow->addWidget(m_controls);
    m_more = new QToolButton(text);
    m_more->setText(QStringLiteral("Aa…"));
    m_more->setToolTip(T("All format settings"));
    m_more->setAutoRaise(true);
    textRow->addWidget(m_more);
    textRow->addStretch(1);
    m_stack->addWidget(text);

    // 1: the sides of the print sheets
    m_sheets = new QWidget(m_stack);
    auto* sheetRow = new QHBoxLayout(m_sheets);
    sheetRow->setContentsMargins(0, 0, 0, 0);
    sheetRow->setSpacing(2);
    m_stack->addWidget(m_sheets);

    m_popup = new QFrame(this, Qt::Popup);
    static_cast<QFrame*>(m_popup)->setFrameShape(QFrame::StyledPanel);
    auto* popupLayout = new QVBoxLayout(m_popup);
    m_full = new FormatControls(m_bridge, false, m_popup);
    popupLayout->addWidget(m_full);
    connect(m_more, &QToolButton::clicked, this, [this] {
        m_full->setFormat(obj(m_bar, "format"));
        m_popup->adjustSize();
        m_popup->move(m_more->mapToGlobal(QPoint(0, m_more->height())));
        m_popup->show();
    });

    connect(m_controls, &FormatControls::changeRequested, this, &ActionStrip::runFormat);
    connect(m_full, &FormatControls::changeRequested, this, &ActionStrip::runFormat);
    setSizePolicy(QSizePolicy::Preferred, QSizePolicy::Fixed);
}

void ActionStrip::runFormat(const QJsonObject& args) {
    m_bridge->op("text.format", args);
}

void ActionStrip::refresh(const QJsonObject& state) {
    const bool spread = str(state, "mode") != QStringLiteral("Sheets");
    if (spread && state.value(QStringLiteral("editing_text")).isDouble()) {
        m_bar = m_bridge->queryObject("text_bar");
        const QJsonObject style = obj(m_bar, "style");
        m_style->setText(str(style, "label"));
        m_style->setToolTip(flag(style, "deviates") ? T("Format style – the text deviates from it (+)")
                                                    : T("Format style"));
        QMenu* menu = m_style->menu();
        menu->clear();
        const QJsonValue current = style.value(QStringLiteral("id"));
        for (const QJsonValue& v : arr(m_bar, "styles")) {
            const QJsonObject s = v.toObject();
            QAction* a = menu->addAction(str(s, "label"));
            a->setCheckable(true);
            a->setChecked(current.isDouble() && current.toInteger() == s.value(QStringLiteral("id")).toInteger());
            const qint64 id = s.value(QStringLiteral("id")).toInteger();
            connect(a, &QAction::triggered, this, [this, id] { m_bridge->op("text.style", QJsonObject{{K("style"), id}}); });
        }
        menu->addSeparator();
        if (flag(style, "deviates")) {
            QAction* update = menu->addAction(T("Update style from this text"));
            update->setToolTip(T("All text boxes with this style follow, except where they deviate themselves."));
            connect(update, &QAction::triggered, this, [this] { m_bridge->op("text.style_update"); });
            const qint64 id = current.toInteger();
            connect(menu->addAction(T("Reset text to style")), &QAction::triggered, this,
                    [this, id] { m_bridge->op("text.style", QJsonObject{{K("style"), id}}); });
        }
        connect(menu->addAction(T("New style from this text")), &QAction::triggered, this,
                [this] { m_bridge->op("text.style_new"); });
        m_controls->setFormat(obj(m_bar, "format"));
        if (m_popup->isVisible()) {
            m_full->setFormat(obj(m_bar, "format"));
        }
        m_text->setEnabled(true);
        m_stack->setCurrentIndex(0);
        return;
    }
    m_popup->hide();
    if (!spread) {
        const QJsonArray sheets = m_bridge->queryArray("sheets");
        const QString key = QString::fromUtf8(QJsonDocument(sheets).toJson(QJsonDocument::Compact));
        if (key != m_sheetKey) {
            m_sheetKey = key;
            auto* row = static_cast<QHBoxLayout*>(m_sheets->layout());
            while (QLayoutItem* item = row->takeAt(0)) {
                delete item->widget();
                delete item;
            }
            auto* group = new QButtonGroup(m_sheets);
            for (const QJsonValue& v : sheets) {
                const QJsonObject s = v.toObject();
                auto* b = new QToolButton(m_sheets);
                b->setText(str(s, "label"));
                b->setToolTip(str(s, "tooltip"));
                b->setCheckable(true);
                b->setChecked(flag(s, "active"));
                b->setAutoRaise(true);
                group->addButton(b);
                const QJsonObject args{{K("sheet"), s.value(QStringLiteral("sheet"))},
                                       {K("side"), s.value(QStringLiteral("side"))}};
                connect(b, &QToolButton::clicked, this, [this, args] { m_bridge->op("select_sheet", args); });
                row->addWidget(b);
            }
            row->addStretch(1);
        }
        m_stack->setCurrentIndex(1);
        return;
    }
    m_sheetKey.clear();
    m_text->setEnabled(false);
    m_stack->setCurrentIndex(0);
}

// ------------------------------------------------------------------------------- StylesPanel

StylesPanel::StylesPanel(Bridge* bridge, QWidget* parent)
    : QWidget(parent), m_bridge(bridge), m_list(new QListWidget(this)) {
    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(0, 0, 0, 0);
    m_list->setMinimumHeight(110);
    m_list->setMaximumHeight(180);
    layout->addWidget(m_list);
    auto* buttons = new QHBoxLayout();
    m_add = new QToolButton(this);
    m_add->setText(T("New style"));
    m_add->setIcon(QIcon::fromTheme(QStringLiteral("list-add")));
    m_add->setToolButtonStyle(Qt::ToolButtonTextBesideIcon);
    m_remove = new QToolButton(this);
    m_remove->setText(T("Delete style"));
    m_remove->setIcon(QIcon::fromTheme(QStringLiteral("list-remove")));
    m_remove->setToolButtonStyle(Qt::ToolButtonTextBesideIcon);
    m_remove->setToolTip(T("Text boxes with this style keep their look and get Body text."));
    buttons->addWidget(m_add);
    buttons->addWidget(m_remove);
    buttons->addStretch(1);
    layout->addLayout(buttons);
    m_uses = new QLabel(this);
    m_uses->setWordWrap(true);
    m_uses->setEnabled(false);
    layout->addWidget(m_uses);
    auto* nameRow = new QFormLayout();
    nameRow->setContentsMargins(0, 0, 0, 0);
    m_name = new QLineEdit(this);
    m_name->setPlaceholderText(T("Style name"));
    nameRow->addRow(T("Name:"), m_name);
    layout->addLayout(nameRow);
    m_form = new FormatControls(bridge, false, this);
    layout->addWidget(m_form);

    connect(m_list, &QListWidget::itemClicked, this, [this](QListWidgetItem* item) {
        const qint64 id = item->data(Qt::UserRole).toLongLong();
        const bool wasSelected = item->data(Qt::UserRole + 1).toBool();
        m_bridge->op("style.select", wasSelected ? QJsonObject{} : QJsonObject{{K("id"), id}});
        refresh();
    });
    connect(m_add, &QToolButton::clicked, this, [this] {
        m_bridge->op("style.new");
        const QJsonArray list = arr(m_bridge->queryObject("styles"), "styles");
        if (!list.isEmpty()) {
            m_bridge->op("style.select", QJsonObject{{K("id"), list.last().toObject().value(QStringLiteral("id"))}});
        }
        refresh();
    });
    connect(m_remove, &QToolButton::clicked, this, [this] {
        m_bridge->op("style.delete");
        refresh();
    });
    connect(m_name, &QLineEdit::editingFinished, this, [this] {
        if (!m_name->text().trimmed().isEmpty()) {
            m_bridge->op("style.rename", QJsonObject{{K("name"), m_name->text()}});
        }
    });
    connect(m_form, &FormatControls::changeRequested, this,
            [this](const QJsonObject& args) { m_bridge->op("style.format", args); });
    refresh();
}

void StylesPanel::refresh() {
    const QJsonObject vm = m_bridge->queryObject("styles");
    {
        const QSignalBlocker b(m_list);
        m_list->clear();
        for (const QJsonValue& v : arr(vm, "styles")) {
            const QJsonObject s = v.toObject();
            auto* item = new QListWidgetItem(
                QStringLiteral("%1\t%2").arg(str(s, "label")).arg(s.value(QStringLiteral("uses")).toInt()), m_list);
            item->setText(str(s, "label"));
            item->setToolTip(Tf("{n} text boxes", {{"n", QString::number(s.value(QStringLiteral("uses")).toInt())}}));
            item->setData(Qt::UserRole, s.value(QStringLiteral("id")).toInteger());
            item->setData(Qt::UserRole + 1, flag(s, "selected"));
            item->setSelected(flag(s, "selected"));
        }
    }
    const QJsonObject selected = obj(vm, "selected");
    const bool has = !selected.isEmpty();
    m_remove->setEnabled(flag(vm, "can_delete"));
    m_name->setVisible(has);
    m_name->parentWidget()->layout();
    m_form->setVisible(has);
    if (auto* form = m_name->parentWidget()->findChild<QFormLayout*>()) {
        if (QWidget* label = form->labelForField(m_name)) {
            label->setVisible(has);
        }
    }
    m_uses->setText(has ? QString()
                        : T("Choose a style to edit it. Text boxes with the style follow, except where they deviate (+)."));
    m_uses->setVisible(!has);
    if (has) {
        if (!m_name->hasFocus()) {
            m_name->setText(str(selected, "label"));
        }
        m_form->setFormat(obj(selected, "format"));
    }
}

} // namespace lumazine
