import { Icon } from "./Icon";
import { levelName } from "./models";
import type { Chat } from "./chat";

type Props = {
  chat: Chat;
  native: boolean;
  menu: string;
  setMenu: (menu: string) => void;
  loadModels: (model?: string) => void;
  changeLevel: (index: number) => void;
};

export function ModelPicker({
  chat,
  native,
  menu,
  setMenu,
  loadModels,
  changeLevel,
}: Props) {
  const { catalog, loading, problem } = chat;
  const selected = catalog?.models.find((m) => m.value === catalog.model);
  const level =
    catalog?.levels.findIndex((l) => l.value === catalog.effort) ?? -1;
  const modelName = selected?.name || selected?.value;
  const strength = levelName(catalog?.levels[level]);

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
        <span>{modelName ?? (loading ? "正在读取模型…" : "选择模型")}</span>
        <b>{strength}</b>
      </button>
      {(menu === "strength" || menu === "models") && (
        <div
          className="menu"
          data-type="effort"
          onClick={(e) => e.stopPropagation()}
        >
          {loading ? (
            <small>正在读取模型…</small>
          ) : (
            <>
              {problem && (
                <>
                  <small className="error">{problem}</small>
                  <button onClick={() => loadModels(chat.retryModel)}>
                    重试
                  </button>
                </>
              )}
              {catalog &&
                (menu === "models" ? (
                  <>
                    <button id="back" onClick={() => setMenu("strength")}>
                      <Icon name="right" />
                      选择模型
                    </button>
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
                          aria-label="推理强度"
                          aria-valuetext={strength}
                          min={0}
                          max={catalog.levels.length - 1}
                          value={level}
                          style={
                            {
                              "--fill":
                                (level /
                                  Math.max(1, catalog.levels.length - 1)) *
                                  100 +
                                "%",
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
                              {levelName(l)}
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
