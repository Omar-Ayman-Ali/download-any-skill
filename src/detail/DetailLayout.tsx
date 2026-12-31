import { ArrowLeft, FileText, Terminal } from "lucide-react";
import { type ReactNode, type RefObject, useState } from "react";
import { useApp } from "../lib/app-state";
import { formatSize } from "../lib/format";
import type { FileInfo } from "../lib/types";
import { Button } from "../ui/Button";

const FILES_PREVIEW = 12;

export function BackButton({ label = "Back" }: { label?: string }) {
  const { canGoBack, back } = useApp();
  if (!canGoBack) return null;
  return (
    <div className="detail-back">
      <Button variant="ghost" size="small" onClick={back}>
        <ArrowLeft size={15} aria-hidden />
        {label}
      </Button>
    </div>
  );
}

interface DetailHeaderProps {
  title: string;
  meta?: ReactNode;
  actions?: ReactNode;
  headerRef?: RefObject<HTMLElement | null>;
}

export function DetailHeader({ title, meta, actions, headerRef }: DetailHeaderProps) {
  return (
    <header ref={headerRef} className="detail-header">
      <div className="detail-heading">
        <h1 className="detail-title">{title}</h1>
        {meta && <div className="detail-meta">{meta}</div>}
      </div>
      {actions && <div className="detail-actions">{actions}</div>}
    </header>
  );
}

interface DetailLayoutProps {
  description?: ReactNode;
  readme: ReactNode;
  side: ReactNode;
}

export function DetailLayout({ description, readme, side }: DetailLayoutProps) {
  return (
    <div className="detail-layout">
      {description && <div className="detail-description-area">{description}</div>}
      <div className="detail-readme-area">{readme}</div>
      <aside className="detail-side">{side}</aside>
    </div>
  );
}

export function DetailSection({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="detail-section">
      <h2 className="detail-section-title">{title}</h2>
      {children}
    </section>
  );
}

const SCRIPT_EXTENSION = /\.(py|sh|js|mjs|cjs|ts|rb|pl|ps1|bat)$/i;

export function isScriptFile(file: FileInfo): boolean {
  return file.executable || SCRIPT_EXTENSION.test(file.path);
}

export function DetailFileList({ files }: { files: FileInfo[] }) {
  const [expanded, setExpanded] = useState(false);
  if (files.length === 0) {
    return <p className="detail-muted">No files listed.</p>;
  }
  const hasMore = files.length > FILES_PREVIEW && !expanded;
  const visible = hasMore ? files.slice(0, FILES_PREVIEW) : files;
  return (
    <div className="detail-files">
      <ul className="detail-file-list">
        {visible.map((file, index) => {
          const Icon = isScriptFile(file) ? Terminal : FileText;
          const added = expanded && index >= FILES_PREVIEW;
          return (
            <li key={file.path} className={`detail-file-row${added ? " detail-file-added" : ""}`}>
              <span className="detail-file-name">
                <Icon size={13} aria-hidden className="detail-file-icon" />
                <span>{file.path}</span>
              </span>
              {file.size !== null && <span className="detail-file-size">{formatSize(file.size)}</span>}
            </li>
          );
        })}
      </ul>
      {hasMore && (
        <Button
          variant="ghost"
          size="small"
          className="detail-files-more"
          onClick={() => setExpanded(true)}
        >
          Show all {files.length} files
        </Button>
      )}
    </div>
  );
}

export function DetailSkeleton() {
  return (
    <div className="detail-layout detail-skeleton" aria-busy="true" aria-label="Loading details">
      <div className="detail-description-area">
        <div className="detail-skel-bar detail-skel-line" />
        <div className="detail-skel-bar detail-skel-line detail-skel-short" />
      </div>
      <div className="detail-readme-area">
        <div className="detail-skel-bar detail-skel-heading" />
        <div className="detail-skel-bar detail-skel-line" />
        <div className="detail-skel-bar detail-skel-line" />
        <div className="detail-skel-bar detail-skel-line detail-skel-mid" />
        <div className="detail-skel-bar detail-skel-block" />
      </div>
      <aside className="detail-side">
        <div className="detail-section">
          <div className="detail-skel-bar detail-skel-label" />
          <div className="detail-skel-bar detail-skel-row" />
          <div className="detail-skel-bar detail-skel-row" />
        </div>
        <div className="detail-section">
          <div className="detail-skel-bar detail-skel-label" />
          <div className="detail-skel-bar detail-skel-row" />
          <div className="detail-skel-bar detail-skel-row" />
        </div>
      </aside>
    </div>
  );
}
