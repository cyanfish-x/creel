import { useState } from "react";
import { useStrings } from "./i18n";
import { Icon } from "./Icon";
import { Select } from "./Select";
import { channels, isHex, presets } from "./theme";
import { useTheme } from "./ThemeRoot";
import { families, sizes } from "./fonts";
import styles from "./appearance.module.css";
import { settingsCx } from "./settingsStyles";

function ColorField({ label, value, onChange }: {
  label: string;
  value: string;
  onChange: (color: string) => void;
}) {
  const [draft, setDraft] = useState<string>();
  const invalid = draft !== undefined && !isHex(draft);
  return (
    <div className={settingsCx("settings-row")}>
      <label className={styles.themeLabel}>
        {label}
        <input type="color" value={value} onChange={(e) => onChange(e.target.value.toUpperCase())} />
      </label>
      <input
        className={styles.themeHex}
        aria-label={label + " HEX"}
        aria-invalid={invalid}
        value={draft ?? value}
        spellCheck={false}
        onFocus={(e) => e.target.select()}
        onChange={(e) => {
          const raw = e.target.value.trim().toUpperCase();
          const next = raw.startsWith("#") ? raw : "#" + raw;
          setDraft(next);
          if (isHex(next)) onChange(next);
        }}
        onBlur={() => setDraft(undefined)}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            e.currentTarget.blur();
          }
        }}
      />
    </div>
  );
}

export function Appearance() {
  const { mode, palette, colors, onMode, onPalette, fonts, onFonts } = useTheme();
  const t = useStrings().settings.appearance;
  const options = Object.entries(presets[mode]);
  const selected = options.find(([, p]) => channels.every((k) => p[k] === palette[k]))?.[0];
  const presetOptions = options.map(([value]) => ({
    value,
    label: t.names[value as keyof typeof t.names],
  }));
  if (!selected) presetOptions.unshift({ value: "custom", label: t.custom });
  const corrected = colors["--bg"] !== palette.background || colors["--ink"] !== palette.foreground
    || colors["--accent"] !== palette.accent;
  return (
    <div className={settingsCx("settings-section", styles.appearance)}>
      <div className={settingsCx("settings-card")}>
        <div className={settingsCx("settings-row")}>
          <span>{t.font}</span>
          <Select label={t.font} value={fonts.family}
            options={families.map(value => ({ value, label: value === "system" ? t.systemFont : value }))}
            onChange={value => onFonts({ ...fonts, family: families.find(f => f === value) ?? "system" })} />
        </div>
        <div className={settingsCx("settings-row")}>
          <span>{t.fontSize}</span>
          <Select label={t.fontSize} value={String(fonts.size)}
            options={sizes.map(size => ({ value: String(size), label: size + "px" }))}
            onChange={value => onFonts({ ...fonts, size: sizes.find(n => String(n) === value) ?? 14 })} />
        </div>
      </div>
      <div className="themeModes">
        {(["light", "dark"] as const).map((m) => (
          <button key={m} type="button" aria-pressed={mode === m} onClick={() => onMode(m)}>
            <Icon name={m === "dark" ? "moon" : "sun"} />{t[m]}
          </button>
        ))}
      </div>
      <div className={settingsCx("settings-card")}>
        <div className={settingsCx("settings-row")}>
          <span>{t.preset}</span>
          <button className={styles.themeReset} type="button" disabled={selected === "creel"}
            onClick={() => onPalette(presets[mode].creel)}>
            <Icon name="undo" />{t.reset}
          </button>
          <Select
            label={t.preset}
            value={selected ?? "custom"}
            options={presetOptions}
            minWidth={144}
            onChange={(value) => {
              const entry = options.find(([id]) => id === value);
              if (entry) onPalette(entry[1]);
            }}
          />
        </div>
        {channels.map((key) => (
          <ColorField key={key} label={t[key]} value={palette[key]}
            onChange={(color) => onPalette({ ...palette, [key]: color })} />
        ))}
      </div>
      {!selected && corrected && <small role="status">{t.adjusted}</small>}
      <h3>{t.preview}</h3>
      <div className={styles.themePreview}>
        <code><b>const</b> accent = <span>"{colors["--accent"]}"</span></code>
        <input aria-label={t.input} placeholder={t.input} />
        <div><span>{t.selection}</span><strong>{t.action}</strong></div>
      </div>
    </div>
  );
}
