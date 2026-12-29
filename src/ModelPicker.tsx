import { formatError } from "./errors";
import { useStrings } from "./i18n";
import { Icon } from "./Icon";
import { levelName } from "./models";
import type { Chat } from "./chat";

type Props = {
  chat: Chat;
  icon?: string;
  native: boolean;
  menu: string;
  setMenu: (menu: string) => void;
  loadModels: (model?: string) => void;
  changeLevel: (index: number) => void;
};

export function ModelPicker({
  chat,
  icon,
  native,
  menu,
  setMenu,
  loadModels,
  changeLevel,
}: Props) {
  const s = useStrings();
  const { catalog, loading, problem } = chat;
  const selected = catalog?.models.find((m) => m.value === catalog.model);
  const level =
    catalog?.levels.findIndex((l) => l.value === catalog.effort) ?? -1;
  const modelName = selected?.name || selected?.value;
  const strength = levelName(catalog?.levels[level], s);

  return (
    <>
      <button
        className="push"
        id="effort"
        title={modelName}
        disabled={!native}
        aria-expanded={menu === "strength" || menu === "models"}
        onClick={(e) => {
          e.stopPropagation();
          setMenu(menu === "strength" || menu === "models" ? "" : "strength");
        }}
      >
        <Icon name={icon ?? chat.agent} />
        <span>
          {modelName ??
            (loading ? s.modelPicker.loading : s.modelPicker.selectModel)}
        </span>
        <b>{strength}</b>
      </button>
      {(menu === "strength" || menu === "models") && (
        <div
          className="menu"
          data-type="effort"
          data-view={menu}
          onClick={(e) => e.stopPropagation()}
        >
          {loading ? (
            <small>{s.modelPicker.loading}</small>
          ) : (
            <>
              {problem && (
                <>
                  <small className="error">{formatError(problem, s.errors)}</small>
                  <button onClick={() => loadModels(chat.retryModel)}>
                    {s.modelPicker.retry}
                  </button>
                </>
              )}
              {catalog &&
                (menu === "models" ? (
                  <>
                    <button id="back" onClick={() => setMenu("strength")}>
                      <Icon name="right" />
                      {s.modelPicker.selectModel}
                    </button>
                    <div className="modelList">
                      {catalog.models.map((m) => (
                        <button
                          data-model={m.value}
                          key={m.value}
                          autoFocus={m.value === catalog.model}
                          aria-pressed={m.value === catalog.model}
                          onClick={() => {
                            setMenu("strength");
                            if (m.value !== catalog.model || problem)
                              void loadModels(m.value);
                          }}
                        >
                          {m.name || m.value}
                          {m.value === catalog.model && <Icon name="check" />}
                        </button>
                      ))}
                    </div>
                  </>
                ) : (
                  <>
                    <output id="value">{strength}</output>
                    <button id="choose" onClick={() => setMenu("models")}>
                      {modelName}
                      <Icon name="right" />
                    </button>
                    {level >= 0 && (
                      <>
                        <input
                          autoFocus
                          id="strength"
                          type="range"
                          aria-label={s.modelPicker.reasoningEffort}
                          aria-valuetext={strength}
                          min={0}
                          max={catalog.levels.length - 1}
                          value={level}
                          style={
                            {
                              "--fill":
                                level / Math.max(1, catalog.levels.length - 1),
                            } as React.CSSProperties
                          }
                          onChange={(e) => changeLevel(e.target.valueAsNumber)}
                        />
                        <div className="ticks">
                          {catalog.levels.map((l, i) => (
                            <button
                              key={l.value}
                              aria-pressed={i === level}
                              onClick={() => changeLevel(i)}
                            >
                              {levelName(l, s)}
                            </button>
                          ))}
                        </div>
                      </>
                    )}
                  </>
                ))}
            </>
          )}
        </div>
      )}
    </>
  );
}
