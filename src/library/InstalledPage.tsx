import { Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import {
  BackButton,
  DetailFileList,
  DetailHeader,
  DetailLayout,
  DetailSection,
  DetailSkeleton,
} from "../detail/DetailLayout";
import { toSkillError } from "../lib/api";
import { useApp } from "../lib/app-state";
import { toolName, registryName } from "../lib/format";
import type { InstalledDetail, SkillError } from "../lib/types";
import { Badge } from "../ui/Badge";
import { Button } from "../ui/Button";
import { Markdown } from "../ui/Markdown";
import { Notice } from "../ui/Notice";

const dateFormatter = new Intl.DateTimeFormat("en", { dateStyle: "medium" });

type LoadState =
  | { status: "loading" }
  | { status: "ready"; data: InstalledDetail }
  | { status: "error"; error: SkillError };

export function InstalledPage({ id }: { id: string }) {
  const { api, view, canGoBack, back, go, remove } = useApp();
  const [state, setState] = useState<LoadState>({ status: "loading" });
  const [attempt, setAttempt] = useState(0);
  const [removing, setRemoving] = useState(false);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  useEffect(() => {
    let active = true;
    setState({ status: "loading" });
    api.readInstalled(id).then(
      (data) => {
        if (active) setState({ status: "ready", data });
      },
      (raw) => {
        if (active) setState({ status: "error", error: toSkillError(raw) });
      },
    );
    return () => {
      active = false;
    };
  }, [api, id, attempt]);

  const fallbackTitle = view.name === "installed" && view.id === id ? view.title : id;
  const data = state.status === "ready" ? state.data : null;

  const handleRemove = async () => {
    if (!data || removing) return;
    setRemoving(true);
    try {
      const removed = await remove(data);
      if (removed && mounted.current) {
        go({ name: "library", filter: "" }, { replace: true });
      }
    } finally {
      if (mounted.current) setRemoving(false);
    }
  };

  return (
    <div className="page detail-page">
      <BackButton />

      {state.status === "error" ? (
        state.error.kind === "notFound" ? (
          <Notice
            title="Skill not found"
            alert
            action={
              canGoBack ? (
                <Button onClick={back}>Go back</Button>
              ) : (
                <Button onClick={() => go({ name: "library", filter: "" })}>My skills</Button>
              )
            }
          >
            {state.error.message}
          </Notice>
        ) : (
          <Notice
            title="Could not load this skill"
            alert
            action={<Button onClick={() => setAttempt((n) => n + 1)}>Retry</Button>}
          >
            {state.error.message}
          </Notice>
        )
      ) : (
        <>
          <DetailHeader
            title={data?.name ?? fallbackTitle}
            meta={
              data ? (
                <>
                  {data.placements.map((place) => (
                    <Badge key={`${place.agent}:${place.path}`}>{toolName[place.agent]}</Badge>
                  ))}
                  <span className="detail-source-text">
                    {data.origin ? data.origin.source : "Added outside this app"}
                  </span>
                </>
              ) : undefined
            }
            actions={
              data ? (
                <Button
                  variant="secondary"
                  size="medium"
                  disabled={removing}
                  aria-label={`Remove ${data.name}`}
                  onClick={() => void handleRemove()}
                >
                  <Trash2 size={15} aria-hidden />
                  Remove
                </Button>
              ) : undefined
            }
          />

          {state.status === "loading" || !data ? (
            <DetailSkeleton />
          ) : (
            <DetailLayout
              description={
                data.description ? <p className="detail-description">{data.description}</p> : undefined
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
                  <DetailSection title="Location">
                    <ul className="detail-placements">
                      {data.placements.map((place) => (
                        <li key={`${place.agent}:${place.path}`} className="detail-placement">
                          <Badge>{toolName[place.agent]}</Badge>
                          <code className="detail-path">{place.path}</code>
                          {place.linkTarget && (
                            <span className="detail-link-note">
                              Link to <code>{place.linkTarget}</code>
                            </span>
                          )}
                        </li>
                      ))}
                    </ul>
                  </DetailSection>

                  <DetailSection title="Files">
                    <DetailFileList files={data.files} />
                  </DetailSection>

                  {data.installedAt !== null && (
                    <DetailSection title="Added">
                      <p className="detail-value">
                        {dateFormatter.format(new Date(data.installedAt * 1000))}
                      </p>
                    </DetailSection>
                  )}

                  {data.origin && (
                    <DetailSection title="Source">
                      <div className="detail-source-origin">
                        <span className="detail-source-origin-name">
                          {registryName[data.origin.registry]}
                        </span>
                        <span className="detail-source-origin-path">{data.origin.source}</span>
                      </div>
                    </DetailSection>
                  )}
                </>
              }
            />
          )}
        </>
      )}
    </div>
  );
}
