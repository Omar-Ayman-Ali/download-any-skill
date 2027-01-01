import { AlertTriangle, ExternalLink } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { getDiscoverCache, seenSkill } from "../discover/cache";
import { toSkillError } from "../lib/api";
import { useApp } from "../lib/app-state";
import { formatCount, refKey, registryName } from "../lib/format";
import type { Risk, SkillDetail, SkillError, SkillRef } from "../lib/types";
import { Badge } from "../ui/Badge";
import { Button } from "../ui/Button";
import { InstallButton } from "../ui/InstallButton";
import { Markdown } from "../ui/Markdown";
import { Notice } from "../ui/Notice";
import {
  BackButton,
  DetailFileList,
  DetailHeader,
  DetailLayout,
  DetailSection,
  DetailSkeleton,
  isScriptFile,
} from "./DetailLayout";

const riskDisplay: Record<Risk, { label: string; tone: "neutral" | "good" | "warn" | "bad" }> = {
  safe: { label: "Safe", tone: "good" },
  low: { label: "Low risk", tone: "good" },
  medium: { label: "Medium risk", tone: "warn" },
  high: { label: "High risk", tone: "bad" },
  critical: { label: "Critical risk", tone: "bad" },
  unknown: { label: "Unknown", tone: "neutral" },
};

type LoadState =
  | { status: "loading" }
  | { status: "ready"; data: SkillDetail }
  | { status: "error"; error: SkillError };

export function SkillPage({ skill }: { skill: SkillRef }) {
  const { api, view, installed, go, notify } = useApp();
  const [state, setState] = useState<LoadState>({ status: "loading" });
  const [attempt, setAttempt] = useState(0);
  const [stuck, setStuck] = useState(false);
  const headerRef = useRef<HTMLElement>(null);
  const barRef = useRef<HTMLDivElement>(null);

  const showHeader = state.status !== "error";

  useEffect(() => {
    if (!showHeader || typeof IntersectionObserver === "undefined") {
      setStuck(false);
      return;
    }
    const header = headerRef.current;
    if (!header) return;
    const root = header.closest(".main");
    if (!root) return;
    const observer = new IntersectionObserver(
      ([entry]) => {
        if (!entry) return;
        const rootTop = entry.rootBounds?.top ?? root.getBoundingClientRect().top;
        const stuck = !entry.isIntersecting && entry.boundingClientRect.top < rootTop;
        // The bar goes away, so its Install button hands the focus to the one in the header.
        if (!stuck && barRef.current?.contains(document.activeElement)) {
          header.querySelector<HTMLElement>(".install-medium")?.focus({ preventScroll: true });
        }
        setStuck(stuck);
      },
      { root },
    );
    observer.observe(header);
    return () => observer.disconnect();
  }, [showHeader]);

  const { registry, source, slug } = skill;
  const key = refKey(skill);
  const fallbackTitle = view.name === "skill" && refKey(view.skill) === key ? view.title : slug;
  const installedMatch =
    installed?.find((item) => item.origin && refKey(item.origin) === key) ?? null;

  useEffect(() => {
    let active = true;
    setState({ status: "loading" });
    api.detail({ registry, source, slug }).then(
      (data) => {
        if (!active) return;
        // The list it was opened from can know more than the skill's own page.
        const seen = seenSkill(getDiscoverCache(api), { registry, source, slug });
        const installs = data.installs ?? seen?.installs ?? null;
        setState({ status: "ready", data: { ...data, installs, official: data.official || seen?.official === true } });
      },
      (raw) => {
        if (active) setState({ status: "error", error: toSkillError(raw) });
      },
    );
    return () => {
      active = false;
    };
  }, [api, registry, source, slug, attempt]);

  const data = state.status === "ready" ? state.data : null;
  const displayName = data?.name ?? fallbackTitle;
  const scriptCount = data ? data.files.filter(isScriptFile).length : 0;

  const openSource = () => {
    if (!data) return;
    api.openUrl(data.url).catch((raw) => {
      const message = toSkillError(raw).message;
      notify({ tone: "error", text: message ? `Could not open that link. ${message}` : "Could not open that link." });
    });
  };

  return (
    <>
      {showHeader && stuck && (
        <div ref={barRef} className="detail-sticky">
          <div className="detail-sticky-bar">
            <div className="detail-sticky-inner">
              <span className="detail-sticky-title">{displayName}</span>
              <InstallButton skill={skill} name={displayName} size="small" />
            </div>
          </div>
        </div>
      )}

      <div className="page detail-page">
        <BackButton />

        {state.status === "error" ? (
          state.error.kind === "notFound" ? (
            <Notice title="This skill is no longer available" alert>
              {state.error.message}
            </Notice>
          ) : (
            <Notice
              title={state.error.kind === "offline" ? "Could not reach the registry" : "Could not load this skill"}
              alert
              action={<Button onClick={() => setAttempt((n) => n + 1)}>Retry</Button>}
            >
              {state.error.message}
            </Notice>
          )
        ) : (
          <>
            <DetailHeader
              headerRef={headerRef}
              title={displayName}
              meta={
                <>
                  <span className="detail-source-text">{skill.source}</span>
                  {data?.installs != null && (
                    <span className="detail-count">{formatCount(data.installs)} installs</span>
                  )}
                  {data?.official && <Badge>Official</Badge>}
                </>
              }
            actions={
              <>
                <InstallButton skill={skill} name={displayName} size="medium" />
                {installedMatch && (
                  <Button
                    variant="secondary"
                    size="medium"
                    onClick={() =>
                      go({ name: "installed", id: installedMatch.id, title: installedMatch.name })
                    }
                  >
                    View in My skills
                  </Button>
                )}
              </>
            }
          />

          {state.status === "loading" || !data ? (
            <DetailSkeleton />
          ) : (
            <DetailLayout
              description={
                <>
                  {data.description && <p className="detail-description">{data.description}</p>}
                  {!data.complete && (
                    <p className="detail-warn-line" role="note">
                      <AlertTriangle size={15} aria-hidden />
                      <span>Some files are missing, such as links or files that could not be downloaded.</span>
                    </p>
                  )}
                </>
              }
              readme={
                data.readme.trim() ? (
                  <Markdown text={data.readme} />
                ) : (
                  <p className="detail-muted">No README included.</p>
                )
              }
              side={
                <>
                  <DetailSection title="Safety">
                    {data.audits === null ? (
                      <p className="detail-warn-line" role="note">
                        <AlertTriangle size={15} aria-hidden />
                        <span>Could not check whether this skill is safe.</span>
                      </p>
                    ) : data.audits.length === 0 ? (
                      <p className="detail-muted">No one has audited this skill yet.</p>
                    ) : (
                      <ul className="detail-audits">
                        {data.audits.map((audit) => {
                          const info = riskDisplay[audit.risk];
                          return (
                            <li key={audit.provider} className="detail-audit-row">
                              <span className="detail-audit-provider">{audit.provider}</span>
                              <Badge tone={info.tone}>{info.label}</Badge>
                            </li>
                          );
                        })}
                      </ul>
                    )}
                    {data.auditsOutdated && (
                      <p className="detail-warn-line" role="note">
                        <AlertTriangle size={15} aria-hidden />
                        <span>These ratings may be for an older version of this skill, or for other files.</span>
                      </p>
                    )}
                    {scriptCount > 0 && (
                      <p className="detail-scripts-note">
                        {scriptCount === 1
                          ? "Contains 1 script your agent may run."
                          : `Contains ${scriptCount} scripts your agent may run.`}
                      </p>
                    )}
                    {data.hooks && (
                      <p className="detail-scripts-note">Runs its own commands when your agent does certain things.</p>
                    )}
                    {data.allowedTools && (
                      <p className="detail-scripts-note">
                        Lets your agent use these without asking you: <code>{data.allowedTools}</code>
                      </p>
                    )}
                  </DetailSection>

                  <DetailSection title="Files">
                    <DetailFileList files={data.files} />
                  </DetailSection>

                  <DetailSection title="Source">
                    <Button variant="secondary" size="small" className="detail-source-button" onClick={openSource}>
                      <ExternalLink size={14} aria-hidden />
                      <span>View on {registryName[data.ref.registry]}</span>
                    </Button>
                  </DetailSection>
                </>
              }
            />
          )}
        </>
      )}
      </div>
    </>
  );
}
