export type ErrorCode =
  | "CLI_NOT_FOUND"
  | "CLI_MANUAL_PATH_INVALID"
  | "CLI_SCRIPT_UNSUPPORTED"
  | "CLI_STOP_UNCONFIRMED"
  | "CLI_TIMEOUT"
  | "CLI_DISCONNECTED"
  | "CLI_MODEL_CONFIG_UNAVAILABLE"
  | "PERMISSION_MISMATCH"
  | "SESSION_IN_USE"
  | "SESSION_BUSY"
  | "MODEL_NONE_AVAILABLE"
  | "MODEL_UNAVAILABLE"
  | "ATTACHMENT_EMPTY"
  | "ATTACHMENT_TOO_LARGE"
  | "ATTACHMENT_UNSUPPORTED_FORMAT"
  | "ATTACHMENT_COUNT_LIMIT"
  | "ATTACHMENT_TOTAL_TOO_LARGE"
  | "STORAGE_ROOT_FORBIDDEN"
  | "STORAGE_DIR_CONFLICT"
  | "STORAGE_NOT_DIR"
  | "GIT_STALE"
  | "GIT_DIFF_TOO_LARGE"
  | "GIT_TIMEOUT"
  | "GIT_UNSUPPORTED_PREVIEW"
  | "GIT_CONFLICT"
  | "FS_UNSUPPORTED_IMAGE"
  | "TERMINAL_LIMIT"
  | "TERMINAL_SPAWN_FAILED"
  | "DESKTOP_ONLY";

export type ErrorFormatterMap = Record<ErrorCode, (arg?: string) => string>;

export type ParsedError = {
  code?: ErrorCode;
  rawCode?: string;
  arg?: string;
  fallback: string;
};

const KNOWN_ERROR_CODES: ReadonlySet<string> = new Set<ErrorCode>([
  "CLI_NOT_FOUND",
  "CLI_MANUAL_PATH_INVALID",
  "CLI_SCRIPT_UNSUPPORTED",
  "CLI_STOP_UNCONFIRMED",
  "CLI_TIMEOUT",
  "CLI_DISCONNECTED",
  "CLI_MODEL_CONFIG_UNAVAILABLE",
  "PERMISSION_MISMATCH",
  "SESSION_IN_USE",
  "SESSION_BUSY",
  "MODEL_NONE_AVAILABLE",
  "MODEL_UNAVAILABLE",
  "ATTACHMENT_EMPTY",
  "ATTACHMENT_TOO_LARGE",
  "ATTACHMENT_UNSUPPORTED_FORMAT",
  "ATTACHMENT_COUNT_LIMIT",
  "ATTACHMENT_TOTAL_TOO_LARGE",
  "STORAGE_ROOT_FORBIDDEN",
  "STORAGE_DIR_CONFLICT",
  "STORAGE_NOT_DIR",
  "GIT_STALE",
  "GIT_DIFF_TOO_LARGE",
  "GIT_TIMEOUT",
  "GIT_UNSUPPORTED_PREVIEW",
  "GIT_CONFLICT",
  "FS_UNSUPPORTED_IMAGE",
  "TERMINAL_LIMIT",
  "TERMINAL_SPAWN_FAILED",
  "DESKTOP_ONLY",
]);

const CREEL_ERR_RE =
  /^\[CREEL_ERR:([A-Z0-9_]+)(?::([a-zA-Z0-9._/@-]+))?\]\s*(.*)$/s;

export function rawErrorMessage(error: unknown): string {
  if (error instanceof Error) {
    return error.message;
  }
  const text = typeof error === "string" ? error : String(error ?? "");
  return text.replace(/^Error:\s*/i, "");
}

export function extractErrorCode(error: unknown): ParsedError {
  const raw = rawErrorMessage(error).trim();
  const match = CREEL_ERR_RE.exec(raw);
  if (!match) {
    return { fallback: raw };
  }
  const [, rawCode, arg, rest] = match;
  const fallback = rest.trim() || raw;
  if (KNOWN_ERROR_CODES.has(rawCode)) {
    return {
      code: rawCode as ErrorCode,
      rawCode,
      ...(arg ? { arg } : {}),
      fallback,
    };
  }
  return {
    rawCode,
    ...(arg ? { arg } : {}),
    fallback,
  };
}

export function formatError(
  error: unknown,
  messages: ErrorFormatterMap,
): string {
  const parsed = extractErrorCode(error);
  if (parsed.code) {
    return messages[parsed.code](parsed.arg);
  }
  return parsed.fallback;
}

export function makeCodedError(
  code: ErrorCode,
  fallback: string,
  arg?: string,
): Error {
  const header = arg ? `[CREEL_ERR:${code}:${arg}]` : `[CREEL_ERR:${code}]`;
  return new Error(`${header} ${fallback}`);
}
