import {
  formatAuthSummary,
  formatCliDetail,
  type CliEnvMap,
  type CliEnvState,
} from "./cliEnv";
import { en, type Strings } from "./locales/en";

export const ONBOARDING_KEY = "creel.onboarding.v1";

export type OnboardingDecision = "pending" | "skip" | "show";

export function loadOnboardingCompleted(
  storage: Storage | undefined = globalThis.localStorage,
): boolean {
  if (!storage) return false;
  try {
    const raw = storage.getItem(ONBOARDING_KEY);
    if (!raw) return false;
    const parsed = JSON.parse(raw) as { completed?: unknown };
    return parsed?.completed === true;
  } catch {
    return false;
  }
}

export function markOnboardingCompleted(
  storage: Storage | undefined = globalThis.localStorage,
): void {
  try {
    storage?.setItem(
      ONBOARDING_KEY,
      JSON.stringify({ completed: true, completedAt: Date.now() }),
    );
  } catch {
    // 存储空间不足或隐私模式时忽略写入错误
  }
}

/**
 * 决定首次运行是否展示极简引导页：
 * - 已完成过引导：直接跳过；
 * - 任一助手仍在检测中：继续等待，避免闪烁误报；
 * - 两家助手均已就绪：静默跳过，不打扰心流；
 * - 至少一家未就绪（未安装/未登录/路径无效/异常）：弹出引导页。
 */
export function evaluateFirstRunOnboarding(
  env: CliEnvMap,
  completed: boolean,
): OnboardingDecision {
  if (completed) return "skip";
  const states = Object.values(env);
  if (states.length === 0) return "pending";
  if (states.some((s) => s.status === "checking")) {
    return "pending";
  }
  if (states.every((s) => s.status === "ready")) {
    return "skip";
  }
  return "show";
}

export function hasAnyReadyCli(env: CliEnvMap): boolean {
  return Object.values(env).some((s) => s.status === "ready");
}

export function onboardingAgentSummary(
  env: CliEnvState,
  strings: Strings = en,
): string {
  switch (env.status) {
    case "checking":
      return strings.onboarding.checkingEnv;
    case "ready": {
      const auth = formatAuthSummary(env, strings) || strings.cliStatus.ready;
      return env.version ? `${auth} · v${env.version}` : auth;
    }
    case "not_logged_in":
      return env.version
        ? `${strings.onboarding.notLoggedIn} · v${env.version}`
        : strings.onboarding.notLoggedIn;
    case "not_found":
      return env.detailCode === "agy_desktop_only"
        ? strings.cliDetailCodes.agy_desktop_only
        : strings.onboarding.notFound;
    case "invalid_path":
      return strings.onboarding.invalidPath;
    case "error":
      return formatCliDetail(env, strings) || strings.onboarding.envError;
  }
}
