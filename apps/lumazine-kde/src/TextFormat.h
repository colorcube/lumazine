// Text formats in lumazine-kde: the full format form (the egui "Aa…" panel, also the body of
// the styles editor), the compact format bar above the canvas while a text frame is edited
// and the image actions shown there while an image frame is selected.
//
// The widgets only draw a format (format_json of crates/shell/src/vm.rs) and emit the change
// as the arguments of "text.format" / "style.format" ({patch}, {bold}, {italic} or {cut}).
#pragma once

#include "Bridge.h"

#include <QJsonObject>
#include <QWidget>

class QAction;
class QButtonGroup;
class QCheckBox;
class QComboBox;
class QDoubleSpinBox;
class QLabel;
class QLineEdit;
class QListWidget;
class QSlider;
class QStackedWidget;
class QToolButton;

namespace lumaprint {
class ColorButton;
}

namespace lumazine {

/// A font family chooser: recently used fonts first, then all (searchable by typing).
class FontCombo : public QWidget {
    Q_OBJECT
public:
    FontCombo(Bridge* bridge, QWidget* parent = nullptr);
    void setFamily(const QString& family, const QString& label);

signals:
    void familyChosen(const QString& family);

private:
    void fill();
    Bridge* m_bridge;
    QComboBox* m_combo;
    QString m_family;
};

/// The controls of one format. `compact`: the bar above the canvas (font, cut, bold,
/// italic, size, fit, alignment, colour); otherwise the full form with labels, line and
/// paragraph spacing and the vertical position.
class FormatControls : public QWidget {
    Q_OBJECT
public:
    FormatControls(Bridge* bridge, bool compact, QWidget* parent = nullptr);
    /// Shows `vm` (format_json).
    void setFormat(const QJsonObject& vm);

signals:
    /// Arguments of "text.format" / "style.format".
    void changeRequested(const QJsonObject& args);
    /// The size spin box starts or ends a drag of its arrows (one undo step).
    void gestureBegin();
    void gestureEnd();

private:
    void patch(const char* key, const QJsonValue& value);

    bool m_compact;
    bool m_setting = false;
    FontCombo* m_font;
    QComboBox* m_weight;
    QComboBox* m_stretch = nullptr;
    QToolButton* m_bold;
    QToolButton* m_italic;
    QDoubleSpinBox* m_size;
    QToolButton* m_fit;
    QButtonGroup* m_align;
    QButtonGroup* m_valign = nullptr;
    QDoubleSpinBox* m_lineSpacing = nullptr;
    QDoubleSpinBox* m_paragraphSpacing = nullptr;
    lumaprint::ColorButton* m_color;
    QJsonObject m_format;
};

/// The strip above the canvas, always the same height: the format bar while a text frame is
/// edited, the image actions while an image frame with a photo is selected, otherwise empty.
class ActionStrip : public QWidget {
    Q_OBJECT
public:
    /// `imageActions`: the actions of the Image menu shown as buttons (nullptr: separator).
    ActionStrip(Bridge* bridge, const QList<QAction*>& imageActions, QWidget* parent = nullptr);
    void refresh(const QJsonObject& state);

private:
    void runFormat(const QJsonObject& args);

    Bridge* m_bridge;
    QStackedWidget* m_stack;
    QToolButton* m_style;
    QSlider* m_zoom;
    FormatControls* m_controls;
    QToolButton* m_more;
    FormatControls* m_full;
    QWidget* m_popup;
    QWidget* m_sheets;
    QString m_sheetKey;
    QJsonObject m_bar;
};

/// Settings dock tab "Styles": the list of text styles, their names and formats.
class StylesPanel : public QWidget {
    Q_OBJECT
public:
    StylesPanel(Bridge* bridge, QWidget* parent = nullptr);
    void refresh();

private:
    Bridge* m_bridge;
    QListWidget* m_list;
    QToolButton* m_add;
    QToolButton* m_remove;
    QLineEdit* m_name;
    QLabel* m_uses;
    FormatControls* m_form;
};

} // namespace lumazine
