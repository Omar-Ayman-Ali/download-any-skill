import { useCallback, useEffect, useState } from "react";
import { toSkillError } from "../lib/api";
import { useApp } from "../lib/app-state";
import type { SkillError } from "../lib/types";
import { Button } from "../ui/Button";
import { Notice } from "../ui/Notice";
import { Spinner } from "../ui/Spinner";
import { dedupeSkills, getDiscoverCache, loadPopular, renewSavedPopular } from "./cache";
import { SkillList, SkillListSkeleton } from "./SkillList";

export function PopularSkills() {
  const { api } = useApp();
  const cache = getDiscoverCache(api);
  const [popular, setPopular] = useState(cache.popular);
  const [error, setError] = useState<SkillError | null>(null);
  // Not when the list was already here.
  const [fresh, setFresh] = useState(false);
  const [loadingMore, setLoadingMore] = useState(false);
  const [moreError, setMoreError] = useState<SkillError | null>(null);

  const load = useCallback(() => {
    setError(null);
    loadPopular(api).then(
      (loaded) => {
        setFresh(true);
        setPopular(loaded);
      },
      (raw) => setError(toSkillError(raw)),
    );
  }, [api]);

  useEffect(() => {
    if (cache.popular) renewSavedPopular(api);
    else load();
  }, [api, cache, load]);

  const loadMore = () => {
    if (!popular || loadingMore) return;
    const { nextPage } = popular;
    setLoadingMore(true);
    setMoreError(null);
    api
      .popular(nextPage)
      .then(
        (page) => {
          cache.popular =
            page.length === 0
              ? { ...popular, hasMore: false }
              : { items: dedupeSkills([...popular.items, ...page]), nextPage: nextPage + 1, hasMore: true };
          setPopular(cache.popular);
        },
        (raw) => setMoreError(toSkillError(raw)),
      )
      .finally(() => setLoadingMore(false));
  };

  return (
    <section className="discover-section discover-popular" aria-labelledby="discover-popular-heading">
      <h2 id="discover-popular-heading" className="discover-section-heading">
        Popular skills
      </h2>

      {error ? (
        <Notice
          title={error.kind === "offline" ? "You appear to be offline" : "Could not load popular skills"}
          alert
          action={
            <Button variant="secondary" onClick={load}>
              Retry
            </Button>
          }
        >
          {error.message}
        </Notice>
      ) : !popular ? (
        <SkillListSkeleton label="Loading popular skills" />
      ) : popular.items.length === 0 ? (
        <Notice title="No popular skills right now">
          Search above or paste a GitHub link such as owner/repo.
        </Notice>
      ) : (
        <SkillList skills={popular.items} name="" fresh={fresh}>
          {moreError ? (
            <div className="discover-more-error" role="alert">
              <span>{moreError.message}</span>
              <Button variant="secondary" size="small" onClick={loadMore}>
                Retry
              </Button>
            </div>
          ) : (
            popular.hasMore && (
              <div className="discover-more">
                <Button variant="secondary" disabled={loadingMore} onClick={loadMore}>
                  {loadingMore && <Spinner />}
                  Show more
                </Button>
              </div>
            )
          )}
        </SkillList>
      )}
    </section>
  );
}
