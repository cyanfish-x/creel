use std::{
    path::Path,
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    sync::{mpsc, oneshot},
    time::timeout,
};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

pub(super) fn compact_text(text: &str, max_chars: usize) -> String {
    let single = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = single.chars();
    let short: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{short}…")
    } else {
        short
    }
}

/// 按字符数截断单行日志并保留原有缩进空白（不压缩连续空格）。
pub(super) fn truncate_line(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let short: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{short}…")
    } else {
        short
    }
}

/// 剥离终端 ANSI 转义序列（CSI / OSC）与不可见控制字符，避免原始转义码进入卡片日志。
pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for n in chars.by_ref() {
                        if ('@'..='~').contains(&n) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(n) = chars.next() {
                        if n == '\x07' {
                            break;
                        }
                        if n == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
            continue;
        }
        if c.is_control() && c != '\t' {
            continue;
        }
        out.push(c);
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OutputStream {
    Stdout,
    Stderr,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct OutputLine {
    pub(super) stream: OutputStream,
    pub(super) text: String,
    pub(super) replace_prev: bool,
}

pub(super) async fn read_progress_lines<R: AsyncRead + Unpin>(
    mut reader: R,
    stream: OutputStream,
    tx: mpsc::Sender<OutputLine>,
) {
    let mut chunk = [0u8; 1024];
    let mut buf: Vec<u8> = Vec::new();
    let mut prev_was_bare_cr = false;
    let mut just_ended_with_cr = false;

    loop {
        match reader.read(&mut chunk).await {
            Ok(0) => break,
            Ok(n) => {
                for &b in &chunk[..n] {
                    if b == b'\r' {
                        let text = String::from_utf8_lossy(&buf).into_owned();
                        buf.clear();
                        let replace = prev_was_bare_cr;
                        prev_was_bare_cr = true;
                        just_ended_with_cr = true;
                        if tx
                            .send(OutputLine {
                                stream,
                                text,
                                replace_prev: replace,
                            })
                            .await
                            .is_err()
                        {
                            return;
                        }
                    } else if b == b'\n' {
                        if just_ended_with_cr {
                            prev_was_bare_cr = false;
                            just_ended_with_cr = false;
                            continue;
                        }
                        let text = String::from_utf8_lossy(&buf).into_owned();
                        buf.clear();
                        let replace = prev_was_bare_cr;
                        prev_was_bare_cr = false;
                        just_ended_with_cr = false;
                        if tx
                            .send(OutputLine {
                                stream,
                                text,
                                replace_prev: replace,
                            })
                            .await
                            .is_err()
                        {
                            return;
                        }
                    } else {
                        just_ended_with_cr = false;
                        if buf.len() < 8192 {
                            buf.push(b);
                        }
                    }
                }
            }
            Err(_) => break,
        }
    }

    if !buf.is_empty() {
        let text = String::from_utf8_lossy(&buf).into_owned();
        let _ = tx
            .send(OutputLine {
                stream,
                text,
                replace_prev: prev_was_bare_cr,
            })
            .await;
    }
}

/// 脱敏输出中的邮箱地址，避免完整邮箱进入日志、UI 摘要或缓存。
pub fn redact_sensitive(text: &str) -> String {
    let mut out = Vec::new();
    for token in text.split_whitespace() {
        let stripped = token.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '<' | '>' | '"' | '\'' | ',' | '.' | ';' | ':'));
        let is_email = stripped.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty()
                && !domain.is_empty()
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
                && !domain.contains('@')
                && !stripped.starts_with("http://")
                && !stripped.starts_with("https://")
        });
        if is_email {
            let replaced = token.replace(stripped, "[redacted-email]");
            out.push(replaced);
        } else {
            out.push(token.to_owned());
        }
    }
    out.join(" ")
}


pub fn extract_auth_url(line: &str) -> Option<String> {
    let idx = line.find("https://")?;
    let rest = &line[idx..];
    let end = rest
        .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`'))
        .unwrap_or(rest.len());
    let mut url = rest[..end].trim_end_matches(|c: char| matches!(c, ')' | ']' | ',' | '.' | ';'));
    if url.len() <= "https://".len() {
        return None;
    }
    if url.contains("...") {
        url = url.trim_end_matches('.');
    }
    Some(url.to_owned())
}

pub(super) async fn run_capture_with_timeout(
    path: &Path,
    args: &[&str],
    dur: Duration,
    proxy_url: Option<&str>,
) -> Result<(bool, String, String), String> {
    let mut cmd = Command::new(path);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    crate::config::apply_proxy_env(&mut cmd, proxy_url);
    let mut child = cmd
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("Failed to start process: {}", redact_sensitive(&e.to_string())))?;

    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let capture = async {
        let mut out_buf = Vec::new();
        let mut err_buf = Vec::new();
        let (out_res, err_res, status_res) = tokio::join!(
            stdout.read_to_end(&mut out_buf),
            stderr.read_to_end(&mut err_buf),
            child.wait()
        );
        let status = status_res.map_err(|e| format!("Failed waiting for process: {e}"))?;
        let _ = (out_res, err_res);
        Ok::<(bool, String, String), String>((
            status.success(),
            String::from_utf8_lossy(&out_buf).into_owned(),
            String::from_utf8_lossy(&err_buf).into_owned(),
        ))
    };

    match timeout(dur, capture).await {
        Ok(res) => res,
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            Err(format!("Command timed out ({}s)", dur.as_secs()))
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum CliProcessOutcome {
    Completed {
        auth_url: Option<String>,
    },
    Cancelled,
    TimedOut {
        minutes: u64,
        auth_url: Option<String>,
    },
    Exited {
        code: Option<i32>,
        last_line: Option<String>,
        auth_url: Option<String>,
    },
    SpawnFailed {
        error: String,
    },
    WaitFailed {
        error: String,
        auth_url: Option<String>,
    },
}

pub(super) async fn run_cli_process(
    executable: &Path,
    args: &[String],
    max_duration: Duration,
    proxy_url: Option<&str>,
    mut cancel_rx: oneshot::Receiver<()>,
    mut on_auth_url: impl FnMut(String),
    mut on_line: impl FnMut(String, bool),
) -> CliProcessOutcome {
    let mut cmd = Command::new(executable);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    crate::config::apply_proxy_env(&mut cmd, proxy_url);
    let mut child = match cmd
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            return CliProcessOutcome::SpawnFailed {
                error: redact_sensitive(&e.to_string()),
            };
        }
    };

    let (line_tx, mut line_rx) = mpsc::channel::<OutputLine>(64);
    if let Some(stdout) = child.stdout.take() {
        let tx = line_tx.clone();
        tokio::spawn(read_progress_lines(stdout, OutputStream::Stdout, tx));
    }
    if let Some(stderr) = child.stderr.take() {
        let tx = line_tx.clone();
        tokio::spawn(read_progress_lines(stderr, OutputStream::Stderr, tx));
    }
    drop(line_tx);

    let mut auth_url: Option<String> = None;
    let mut last_line: Option<String> = None;
    let mut last_stream: Option<OutputStream> = None;
    let mut handle_line = |item: OutputLine| {
        let cleaned = strip_ansi(&item.text);
        let trimmed_end = cleaned.trim_end();
        if trimmed_end.trim().is_empty() {
            return;
        }
        let redacted = redact_sensitive(trimmed_end);
        // 保留行首缩进（供滚动日志框显示），但单行摘要与 URL 提取仍使用去除首尾空白的文本。
        let leading_ws: String = trimmed_end
            .chars()
            .take_while(|c| c.is_whitespace())
            .collect();
        let line_with_indent = if leading_ws.is_empty() {
            redacted.clone()
        } else {
            format!("{leading_ws}{redacted}")
        };
        if let Some(url) = extract_auth_url(trimmed_end.trim()) {
            if auth_url.as_deref() != Some(url.as_str()) {
                auth_url = Some(url.clone());
                on_auth_url(url);
            }
        }
        let replace = item.replace_prev && last_stream == Some(item.stream);
        last_stream = Some(item.stream);
        last_line = Some(redacted);
        on_line(line_with_indent, replace);
    };

    let deadline = tokio::time::Instant::now() + max_duration;
    let mut pipes_open = true;
    let exit_status = loop {
        tokio::select! {
            _ = &mut cancel_rx => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return CliProcessOutcome::Cancelled;
            }
            _ = tokio::time::sleep_until(deadline) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return CliProcessOutcome::TimedOut {
                    minutes: (max_duration.as_secs() / 60).max(1),
                    auth_url,
                };
            }
            maybe_line = line_rx.recv(), if pipes_open => {
                match maybe_line {
                    Some(line) => handle_line(line),
                    None => pipes_open = false,
                }
            }
            res = child.wait() => {
                break res;
            }
        }
    };

    // 短暂排空管道里残留的输出，避免漏掉刚打印的授权链接或失败原因。
    let _ = timeout(Duration::from_millis(150), async {
        while let Some(line) = line_rx.recv().await {
            handle_line(line);
        }
    })
    .await;

    match exit_status {
        Ok(status) if status.success() => CliProcessOutcome::Completed { auth_url },
        Ok(status) => CliProcessOutcome::Exited {
            code: status.code(),
            last_line,
            auth_url,
        },
        Err(e) => CliProcessOutcome::WaitFailed {
            error: redact_sensitive(&e.to_string()),
            auth_url,
        },
    }
}

