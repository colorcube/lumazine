// The tabs of the settings dock (egui "Format", "Layout", "Output").
#pragma once

#include "Bridge.h"

#include <QWidget>

class QCheckBox;
class QComboBox;
class QDoubleSpinBox;
class QGridLayout;
class QLabel;
class QLineEdit;
class QPushButton;
class QVBoxLayout;

namespace lumaprint {
class PrinterPanel;
class Section;
}

namespace lumazine {

class StylesPanel;

/// Tab "Format": title, format presets, the three layers of the geometry, marks, gutter rule.
class FormatPanel : public QWidget {
    Q_OBJECT
public:
    FormatPanel(Bridge* bridge, QWidget* parent = nullptr);
    void refresh();

private:
    Bridge* m_bridge;
    QLineEdit* m_title;
    QComboBox* m_preset;
    QDoubleSpinBox* m_sheetW;
    QDoubleSpinBox* m_sheetH;
    QDoubleSpinBox* m_trimW;
    QDoubleSpinBox* m_trimH;
    QDoubleSpinBox* m_bleed;
    QDoubleSpinBox* m_printerMargin;
    QLabel* m_fit;
    QLabel* m_fitDetail;
    QComboBox* m_marks;
    QComboBox* m_gutter;
};

/// Tab "Layout": page layouts of the active page, margins and the text styles.
class LayoutPanel : public QWidget {
    Q_OBJECT
public:
    LayoutPanel(Bridge* bridge, QWidget* parent = nullptr);
    void refresh();

private:
    Bridge* m_bridge;
    QLabel* m_pageTitle;
    QWidget* m_pageGrid;
    QLabel* m_spreadTitle;
    QWidget* m_spreadGrid;
    QDoubleSpinBox* m_outer;
    QDoubleSpinBox* m_gutter;
    QDoubleSpinBox* m_top;
    QDoubleSpinBox* m_bottom;
    QDoubleSpinBox* m_gap;
    StylesPanel* m_styles;
    QString m_templatesKey;
};

/// Tab "Output": papers (printer, ICC, intent), separate cover, duplex and the print passes.
class OutputPanel : public QWidget {
    Q_OBJECT
public:
    OutputPanel(Bridge* bridge, QWidget* parent = nullptr);
    void refresh();

signals:
    void calibrateRequested();
    void exportRequested();

private:
    struct PaperUi {
        lumaprint::Section* section = nullptr;
        lumaprint::PrinterPanel* printer = nullptr;
        QLabel* icc = nullptr;
        QPushButton* chooseIcc = nullptr;
        QPushButton* clearIcc = nullptr;
        QComboBox* intent = nullptr;
    };
    PaperUi buildPaper(bool cover, QVBoxLayout* into);
    void refreshPaper(PaperUi& ui, const QJsonObject& vm);

    Bridge* m_bridge;
    PaperUi m_inner;
    PaperUi m_cover;
    QCheckBox* m_separateCover;
    QLabel* m_duplexOffset;
    QComboBox* m_flip;
    QCheckBox* m_reverse;
    QWidget* m_passes;
    QVBoxLayout* m_passLayout;
    QLabel* m_status;
    QString m_passKey;
};

} // namespace lumazine
