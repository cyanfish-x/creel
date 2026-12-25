import { isTauri } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import type { ReactNode } from "react";

type ExternalLinkProps = {
  href: string;
  className?: string;
  children: ReactNode;
  onErrorChange: (failedUrl?: string) => void;
};

export function ExternalLink({ href, className, children, onErrorChange }: ExternalLinkProps) {
  return (
    <a
      className={className}
      href={href}
      target="_blank"
      rel="noreferrer"
      onClick={async (event) => {
        if (!isTauri()) return;
        event.preventDefault();
        onErrorChange();
        try {
          await openUrl(href);
        } catch {
          onErrorChange(href);
        }
      }}
    >
      {children}
    </a>
  );
}
