#include "optiscaler_panel.h"
#include "shm_binder.h"

#include <QCheckBox>
#include <QComboBox>
#include <QDateTime>
#include <QDir>
#include <QFile>
#include <QFileDialog>
#include <QFormLayout>
#include <QGroupBox>
#include <QHBoxLayout>
#include <QLabel>
#include <QLineEdit>
#include <QMessageBox>
#include <QPushButton>
#include <QSet>
#include <QSettings>
#include <QVBoxLayout>

namespace {

struct Preset {
    const char* name;
    QMap<QString, QString> values;
};

// Hidden baseline: the keys that made NR actually apply in Cyberpunk. Debug and
// compare are cleared and ApplyModel is on in every preset; WorkScale 1.0 and
// one pass avoid the metallic over-processing seen at 1.5x / 3 passes.
QMap<QString, QString> baseline(bool enabled) {
    QMap<QString, QString> m;
    m[QStringLiteral("Enabled")] = enabled ? QStringLiteral("true") : QStringLiteral("false");
    m[QStringLiteral("RunBeforeSR")] = QStringLiteral("false");
    m[QStringLiteral("DeferredDLSS")] = QStringLiteral("false");
    m[QStringLiteral("ResidualAcrossRR")] = QStringLiteral("false");
    m[QStringLiteral("Transfer")] = QStringLiteral("4");
    m[QStringLiteral("WorkingScale")] = QStringLiteral("1.0");
    m[QStringLiteral("ApplyModel")] = QStringLiteral("true");
    m[QStringLiteral("Compare")] = QStringLiteral("0");
    m[QStringLiteral("DebugView")] = QStringLiteral("0");
    m[QStringLiteral("MaxRatio")] = QStringLiteral("2.0");
    return m;
}

QList<Preset> makePresets() {
    QList<Preset> presets;
    presets << Preset{"NR Off", baseline(false)};

    auto natural = baseline(true);
    natural[QStringLiteral("Preset")] = QStringLiteral("1");  // original AARDWOLD model
    natural[QStringLiteral("Style")] = QStringLiteral("1");   // Natural
    natural[QStringLiteral("Passes")] = QStringLiteral("1");
    natural[QStringLiteral("TransferStrength")] = QStringLiteral("1.0");
    natural[QStringLiteral("ColourStrength")] = QStringLiteral("1.0");
    presets << Preset{"Natural (original model, 1 pass)", natural};

    auto debug = natural;
    debug[QStringLiteral("DebugView")] = QStringLiteral("3");  // amplify the edit x20
    presets << Preset{"Debug: amplified x20", debug};
    return presets;
}

double number(const QMap<QString, QString>& cfg, const QString& key, double fallback) {
    const auto it = cfg.constFind(key);
    if (it == cfg.constEnd()) return fallback;
    bool ok = false;
    const double v = it->toDouble(&ok);
    return ok ? v : fallback;
}

void setCombo(QComboBox* combo, const QString& value, const QString& fallback) {
    const int i = combo->findData(value.isEmpty() ? fallback : value);
    combo->setCurrentIndex(i < 0 ? combo->findData(fallback) : i);
}

bool hasNrSection(const QString& path) {
    if (path.isEmpty()) return false;
    QFile f(path);
    if (!f.open(QIODevice::ReadOnly | QIODevice::Text)) return false;
    const QByteArray data = f.readAll();
    f.close();
    return data.contains("[DlssNr]");
}

// Find a game's OptiScaler.ini without making the user hunt for it. Steam
// libraries come from libraryfolders.vdf; the Epic install lives under the
// mounted games drive. A saved path is only used if it still has [DlssNr].
QString detectIniPath() {
    QStringList gamesRoots;
    const QString home = QDir::homePath();
    gamesRoots << home + QStringLiteral("/.local/share/Steam/steamapps/common");
    QFile vdf(home + QStringLiteral("/.local/share/Steam/steamapps/libraryfolders.vdf"));
    if (vdf.open(QIODevice::ReadOnly | QIODevice::Text)) {
        const QString text = QString::fromUtf8(vdf.readAll());
        vdf.close();
        int pos = 0;
        while ((pos = text.indexOf(QStringLiteral("\"path\""), pos)) >= 0) {
            const int q1 = text.indexOf(QLatin1Char('"'), pos + 6);
            const int q2 = q1 < 0 ? -1 : text.indexOf(QLatin1Char('"'), q1 + 1);
            if (q2 > q1) gamesRoots << text.mid(q1 + 1, q2 - q1 - 1) + QStringLiteral("/steamapps/common");
            pos = q2 < 0 ? pos + 6 : q2 + 1;
        }
    }
    const QDir media(QStringLiteral("/run/media/") + qEnvironmentVariable("USER"));
    for (const QString& entry : media.entryList(QDir::Dirs | QDir::NoDotAndDotDot))
        gamesRoots << media.filePath(entry) + QStringLiteral("/Games");

    QStringList candidates;
    for (const QString& root : gamesRoots) {
        candidates << root + QStringLiteral("/Cyberpunk2077/bin/x64/OptiScaler.ini")
                   << root + QStringLiteral("/epic-games/Cyberpunk2077/bin/x64/OptiScaler.ini")
                   << root + QStringLiteral("/Where Winds Meet/Engine/Binaries/Win64r/OptiScaler.ini");
    }
    candidates << QDir::currentPath() + QStringLiteral("/OptiScaler.ini")
               << QDir::currentPath() + QStringLiteral("/bin/x64/OptiScaler.ini");
    for (const QString& c : candidates)
        if (hasNrSection(c)) return c;
    return QString();
}

}  // namespace

OptiScalerDialog::OptiScalerDialog(QWidget* parent) : QDialog(parent) {
    setWindowTitle(tr("OptiScaler DLSS-NR Control"));
    resize(520, 480);

    auto* root = new QVBoxLayout(this);

    auto* pathRow = new QHBoxLayout;
    pathEdit = new QLineEdit(this);
    pathEdit->setObjectName(QStringLiteral("iniPathEdit"));
    pathEdit->setPlaceholderText(tr("/path/to/OptiScaler.ini"));
    browseBtn = new QPushButton(tr("Browse..."), this);
    reloadBtn = new QPushButton(tr("Reload"), this);
    pathRow->addWidget(pathEdit, 1);
    pathRow->addWidget(browseBtn);
    pathRow->addWidget(reloadBtn);
    root->addLayout(pathRow);

    presetCombo = new QComboBox(this);
    presetCombo->addItem(tr("(select a preset)"));
    for (const auto& p : makePresets()) presetCombo->addItem(QString::fromUtf8(p.name));
    auto* presetRow = new QHBoxLayout;
    presetRow->addWidget(new QLabel(tr("Preset"), this));
    presetRow->addWidget(presetCombo, 1);
    auto* applyPresetBtn = new QPushButton(tr("Apply preset"), this);
    presetRow->addWidget(applyPresetBtn);
    root->addLayout(presetRow);

    auto* essentials = new QGroupBox(tr("Settings that change the picture"), this);
    auto* form = new QFormLayout(essentials);
    modelPreset = new QComboBox(essentials);
    modelPreset->addItem(tr("1 - Original (310.8 weights)"), QStringLiteral("1"));
    modelPreset->addItem(tr("2 - Optimized FP8 (310.9)"), QStringLiteral("2"));
    modelPreset->setToolTip(FormatTip(tr("Preset 1 is the same AARDWOLD network as 310.8.\nPreset 2 is the smaller FP8 network added in 310.9.")));
    style = new QComboBox(essentials);
    style->addItem(tr("Standard"), QStringLiteral("0"));
    style->addItem(tr("Natural"), QStringLiteral("1"));
    style->addItem(tr("Cinematic"), QStringLiteral("2"));
    passes = new QComboBox(essentials);
    passes->addItem(tr("1"), QStringLiteral("1"));
    passes->addItem(tr("2"), QStringLiteral("2"));
    passes->addItem(tr("3"), QStringLiteral("3"));
    transferStrength = new SliderEdit(essentials, 0.0, 4.0, 0.05, 1.0);
    colourStrength = new SliderEdit(essentials, 0.0, 4.0, 0.05, 1.0);
    guard = new SliderEdit(essentials, 1.0, 4.0, 0.1, 2.0);
    transferStrength->setToolTip(FormatTip(tr("Composition blend - the control that visibly changes the result.\n0 keeps the game's light; 1 is the full edit.")));
    guard->setToolTip(FormatTip(tr("Ceiling on brightening. 1.0 darkens the picture; 2.0 is the working default.")));
    form->addRow(tr("Model"), modelPreset);
    form->addRow(tr("Style"), style);
    form->addRow(tr("Passes"), passes);
    form->addRow(tr("Transfer strength"), transferStrength);
    form->addRow(tr("Colour strength"), colourStrength);
    form->addRow(tr("Highlight guard"), guard);
    root->addWidget(essentials);

    auto* gates = new QGroupBox(tr("Must be right for any edit to show"), this);
    auto* gateForm = new QFormLayout(gates);
    enabledBox = new QCheckBox(tr("NR enabled"), gates);
    applyModelBox = new QCheckBox(tr("Apply model"), gates);
    compareBox = new QCheckBox(tr("Compare mode"), gates);
    debugBox = new QCheckBox(tr("Debug: amplified x20"), gates);
    applyModelBox->setToolTip(FormatTip(tr("When off, OptiScaler computes the model but discards the result.\nThe session's 'no difference' states were all ApplyModel off or Debug/Compare on.")));
    gateForm->addRow(enabledBox);
    gateForm->addRow(applyModelBox);
    gateForm->addRow(compareBox);
    gateForm->addRow(debugBox);
    root->addWidget(gates);

    statusLabel = new QLabel(this);
    statusLabel->setWordWrap(true);
    root->addWidget(statusLabel);

    auto* buttons = new QHBoxLayout;
    buttons->addStretch(1);
    auto* applyBtn = new QPushButton(tr("Apply custom"), this);
    auto* closeBtn = new QPushButton(tr("Close"), this);
    buttons->addWidget(applyBtn);
    buttons->addWidget(closeBtn);
    root->addLayout(buttons);

    connect(browseBtn, &QPushButton::clicked, this, &OptiScalerDialog::browse);
    connect(reloadBtn, &QPushButton::clicked, this, &OptiScalerDialog::reload);
    connect(applyPresetBtn, &QPushButton::clicked, this, &OptiScalerDialog::applyPreset);
    connect(applyBtn, &QPushButton::clicked, this, &OptiScalerDialog::applyCustom);
    connect(closeBtn, &QPushButton::clicked, this, &QDialog::reject);

    QSettings settings(QStringLiteral("DLSS5VKLayer"), QStringLiteral("OptiScaler"));
    QString saved = settings.value(QStringLiteral("iniPath")).toString();
    if (!hasNrSection(saved)) saved = detectIniPath();
    pathEdit->setText(saved);
    load();
}

QString OptiScalerDialog::iniPath() const {
    return pathEdit->text().trimmed();
}

void OptiScalerDialog::browse() {
    const QString p = QFileDialog::getOpenFileName(this, tr("OptiScaler.ini"), iniPath(),
                                                    QStringLiteral("OptiScaler.ini (OptiScaler.ini);;All files (*)"));
    if (p.isEmpty()) return;
    pathEdit->setText(p);
    QSettings settings(QStringLiteral("DLSS5VKLayer"), QStringLiteral("OptiScaler"));
    settings.setValue(QStringLiteral("iniPath"), p);
    backedUp = false;
    load();
}

void OptiScalerDialog::reload() {
    backedUp = false;
    load();
}

QMap<QString, QString> OptiScalerDialog::readSection(const QString& path) const {
    QMap<QString, QString> out;
    QFile f(path);
    if (!f.open(QIODevice::ReadOnly | QIODevice::Text)) return out;
    bool inSection = false;
    while (!f.atEnd()) {
        QString line = QString::fromUtf8(f.readLine()).trimmed();
        if (line.startsWith(QLatin1Char('[')) && line.endsWith(QLatin1Char(']'))) {
            inSection = line.compare(QStringLiteral("[DlssNr]"), Qt::CaseInsensitive) == 0;
            continue;
        }
        if (!inSection || line.startsWith(QLatin1Char(';')) || line.startsWith(QLatin1Char('#')))
            continue;
        const int eq = line.indexOf(QLatin1Char('='));
        if (eq > 0) out.insert(line.left(eq).trimmed(), line.mid(eq + 1).trimmed());
    }
    return out;
}

void OptiScalerDialog::load() {
    const QString p = iniPath();
    const auto cfg = readSection(p);
    if (cfg.isEmpty()) {
        statusLabel->setText(tr("No [DlssNr] section found at %1. Browse to the game's OptiScaler.ini.")
                                 .arg(p.isEmpty() ? tr("(no path)") : p));
        return;
    }
    setCombo(modelPreset, cfg.value(QStringLiteral("Preset")), QStringLiteral("1"));
    setCombo(style, cfg.value(QStringLiteral("Style")), QStringLiteral("0"));
    setCombo(passes, cfg.value(QStringLiteral("Passes")), QStringLiteral("1"));
    transferStrength->setDoubleValue(number(cfg, QStringLiteral("TransferStrength"), 1.0));
    colourStrength->setDoubleValue(number(cfg, QStringLiteral("ColourStrength"), 1.0));
    guard->setDoubleValue(number(cfg, QStringLiteral("MaxRatio"), 2.0));
    const auto isTrue = [&cfg](const QString& key, bool fallback) {
        const auto it = cfg.constFind(key);
        if (it == cfg.constEnd()) return fallback;
        return it->compare(QStringLiteral("true"), Qt::CaseInsensitive) == 0;
    };
    enabledBox->setChecked(isTrue(QStringLiteral("Enabled"), true));
    applyModelBox->setChecked(isTrue(QStringLiteral("ApplyModel"), true));
    compareBox->setChecked(number(cfg, QStringLiteral("Compare"), 0) != 0);
    debugBox->setChecked(number(cfg, QStringLiteral("DebugView"), 0) != 0);
    presetCombo->setCurrentIndex(0);
    statusLabel->setText(tr("Loaded %1. Changes take effect after a RESTART of the game.")
                             .arg(p));
}

bool OptiScalerDialog::patchSection(const QString& path,
                                    const QMap<QString, QString>& changes, QString* error) {
    QFile f(path);
    if (!f.open(QIODevice::ReadOnly | QIODevice::Text)) {
        if (error) *error = tr("cannot read OptiScaler.ini");
        return false;
    }
    QStringList lines;
    while (!f.atEnd()) lines << QString::fromUtf8(f.readLine()).remove(QLatin1String("\r"));
    f.close();

    if (!backedUp) {
        QFile::copy(path, path + QStringLiteral(".bak-dlssnr-gui-") +
                              QDateTime::currentDateTime().toString(QStringLiteral("yyyyMMdd-HHmmss")));
        backedUp = true;
    }

    bool inSection = false;
    QSet<QString> applied;
    for (int i = 0; i < lines.size(); ++i) {
        const QString line = lines.at(i).trimmed();
        if (line.startsWith(QLatin1Char('[')) && line.endsWith(QLatin1Char(']'))) {
            inSection = line.compare(QStringLiteral("[DlssNr]"), Qt::CaseInsensitive) == 0;
            continue;
        }
        if (!inSection || line.startsWith(QLatin1Char(';')) || line.startsWith(QLatin1Char('#')))
            continue;
        const int eq = line.indexOf(QLatin1Char('='));
        if (eq <= 0) continue;
        const QString key = line.left(eq).trimmed();
        if (changes.contains(key)) {
            lines[i] = key + QLatin1Char('=') + changes.value(key);
            applied.insert(key);
        }
    }

    QStringList missing;
    for (auto it = changes.constBegin(); it != changes.constEnd(); ++it)
        if (!applied.contains(it.key())) missing << it.key() + QLatin1Char('=') + it.value();
    if (!missing.isEmpty()) {
        int insertAt = -1;
        bool seen = false;
        for (int i = 0; i < lines.size(); ++i) {
            const QString line = lines.at(i).trimmed();
            if (line.compare(QStringLiteral("[DlssNr]"), Qt::CaseInsensitive) == 0) seen = true;
            else if (seen && line.startsWith(QLatin1Char('['))) { insertAt = i; break; }
        }
        if (insertAt < 0) {
            lines << QStringLiteral("[DlssNr]");
            insertAt = lines.size();
        }
        for (int i = 0; i < missing.size(); ++i) lines.insert(insertAt + i, missing.at(i));
    }

    QFile out(path);
    if (!out.open(QIODevice::WriteOnly | QIODevice::Text)) {
        if (error) *error = tr("cannot write OptiScaler.ini");
        return false;
    }
    for (const QString& line : lines) out.write((line + QLatin1String("\n")).toUtf8());
    return true;
}

void OptiScalerDialog::applyPreset() {
    const int index = presetCombo->currentIndex();
    if (index <= 0) {
        statusLabel->setText(tr("Pick a preset first."));
        return;
    }
    QString error;
    if (!patchSection(iniPath(), makePresets().at(index - 1).values, &error)) {
        statusLabel->setText(tr("Error: %1").arg(error));
        return;
    }
    load();
    statusLabel->setText(tr("Preset applied. RESTART the game to activate it."));
}

void OptiScalerDialog::applyCustom() {
    QMap<QString, QString> changes;
    changes[QStringLiteral("Enabled")] = enabledBox->isChecked() ? QStringLiteral("true") : QStringLiteral("false");
    changes[QStringLiteral("ApplyModel")] = applyModelBox->isChecked() ? QStringLiteral("true") : QStringLiteral("false");
    changes[QStringLiteral("Compare")] = compareBox->isChecked() ? QStringLiteral("1") : QStringLiteral("0");
    changes[QStringLiteral("DebugView")] = debugBox->isChecked() ? QStringLiteral("3") : QStringLiteral("0");
    changes[QStringLiteral("Preset")] = modelPreset->currentData().toString();
    changes[QStringLiteral("Style")] = style->currentData().toString();
    changes[QStringLiteral("Passes")] = passes->currentData().toString();
    changes[QStringLiteral("TransferStrength")] = QString::number(transferStrength->doubleValue(), 'f', 2);
    changes[QStringLiteral("ColourStrength")] = QString::number(colourStrength->doubleValue(), 'f', 2);
    changes[QStringLiteral("MaxRatio")] = QString::number(guard->doubleValue(), 'f', 2);

    QString error;
    if (!patchSection(iniPath(), changes, &error)) {
        statusLabel->setText(tr("Error: %1").arg(error));
        return;
    }
    load();
    statusLabel->setText(tr("Saved. RESTART the game to activate; edit the ini only while it is closed."));
}
