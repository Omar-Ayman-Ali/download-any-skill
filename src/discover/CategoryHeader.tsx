import { ArrowLeft } from "lucide-react";
import { useRef, useState } from "react";
import { usePillGlide } from "../lib/motion";
import { Button } from "../ui/Button";
import type { Category, Topic } from "./categories";

interface CategoryHeaderProps {
  category: Category;
  activeTopic: Topic;
  /** It was opened from the index just now, so it comes in with an animation. */
  opened: boolean;
  onBack: () => void;
  onSelectTopic: (search: string) => void;
}

export function CategoryHeader({
  category,
  activeTopic,
  opened,
  onBack,
  onSelectTopic,
}: CategoryHeaderProps) {
  const topicsRef = useRef<HTMLDivElement>(null);
  usePillGlide(topicsRef, ".discover-topic-active", activeTopic[1]);

  const [intro] = useState(opened);
  const Icon = category.icon;

  return (
    <header className={`discover-category-header ${intro ? "discover-category-opened" : ""}`}>
      <div className="discover-category-back">
        <Button variant="ghost" size="small" onClick={onBack}>
          <ArrowLeft size={15} aria-hidden />
          All categories
        </Button>
      </div>

      <div className="discover-category-heading-row">
        <span className="discover-category-badge">
          <Icon size={22} strokeWidth={1.8} data-flight={category.id} aria-hidden />
        </span>
        <h1 className="discover-category-title">{category.name}</h1>
      </div>

      <div ref={topicsRef} className="discover-topics" role="group" aria-label="Topics">
        {category.topics.map(([name, search]) => {
          const active = search === activeTopic[1];
          return (
            <button
              key={search}
              type="button"
              className={`discover-topic${active ? " discover-topic-active" : ""}`}
              aria-pressed={active}
              onClick={() => onSelectTopic(search)}
            >
              {name}
            </button>
          );
        })}
      </div>
    </header>
  );
}
