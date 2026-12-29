// Settings → Duplex calibration… (egui dialog of the same name): print the calibration sheet,
// read the offset and keep it per printer and paper size.
#pragma once

#include "Bridge.h"

#include <QDialog>

class QComboBox;
class QDoubleSpinBox;
class QLabel;
class QPushButton;
class QTreeWidget;

namespace lumazine {

class DuplexCalibrationDialog : public QDialog {
    Q_OBJECT
public:
    DuplexCalibrationDialog(Bridge* bridge, QWidget* parent = nullptr);
    void refresh();

private:
    Bridge* m_bridge;
    QComboBox* m_paper;
    QLabel* m_printer;
    QLabel* m_size;
    QLabel* m_flip;
    QDoubleSpinBox* m_x;
    QDoubleSpinBox* m_y;
    QPushButton* m_side1;
    QPushButton* m_side2;
    QLabel* m_noPrinter;
    QLabel* m_status;
    QLabel* m_savedTitle;
    QTreeWidget* m_saved;
};

} // namespace lumazine
