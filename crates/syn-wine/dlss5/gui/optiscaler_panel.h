#pragma once

#include <QDialog>
#include <QMap>
#include <QString>

class QCheckBox;
class QComboBox;
class QLabel;
class QLineEdit;
class QPushButton;
class SliderEdit;

// Desktop counterpart of the Cyberpunk CET "DLSS NR Control" panel, but only
// the settings that matter: the ones that make the model edit visible and the
// ones that can silently make a running model look like a no-op.
class OptiScalerDialog : public QDialog {
    Q_OBJECT

  public:
    explicit OptiScalerDialog(QWidget* parent = nullptr);

  private slots:
    void browse();
    void reload();
    void applyPreset();
    void applyCustom();

  private:
    QString iniPath() const;
    void load();
    QMap<QString, QString> readSection(const QString& path) const;
    bool patchSection(const QString& path, const QMap<QString, QString>& changes, QString* error);

    QLineEdit* pathEdit = nullptr;
    QPushButton* browseBtn = nullptr;
    QPushButton* reloadBtn = nullptr;
    QComboBox* presetCombo = nullptr;
    QLabel* statusLabel = nullptr;

    QComboBox* modelPreset = nullptr;
    QComboBox* style = nullptr;
    QComboBox* passes = nullptr;
    SliderEdit* transferStrength = nullptr;
    SliderEdit* colourStrength = nullptr;
    SliderEdit* guard = nullptr;

    QCheckBox* enabledBox = nullptr;
    QCheckBox* applyModelBox = nullptr;
    QCheckBox* compareBox = nullptr;
    QCheckBox* debugBox = nullptr;

    bool backedUp = false;
};
