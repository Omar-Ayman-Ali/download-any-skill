import { useEffect, useState } from "react";
import { categoryGroups } from "./categories";
import type { DiscoverCache } from "./cache";

interface CategoryIndexProps {
  cache: DiscoverCache;
  returningFrom?: string;
  onSelect: (categoryId: string) => void;
}

export function CategoryIndex({ cache, returningFrom, onSelect }: CategoryIndexProps) {
  const [intro] = useState(() => !cache.homeIndexShown && !returningFrom);

  useEffect(() => {
    cache.homeIndexShown = true;
  }, [cache]);

  const className = [
    "discover-categories",
    intro ? "discover-categories-intro" : "",
    returningFrom ? "discover-categories-returning" : "",
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <nav className={className} aria-label="Categories">
      {categoryGroups.map((group) => (
        <div key={group.name} className="discover-category-group">
          <h2 className="discover-category-heading">{group.name}</h2>
          <ul className="discover-category-list">
            {group.categories.map((category) => {
              const Icon = category.icon;
              const isReturning = returningFrom === category.id;
              return (
                <li key={category.id}>
                  <button
                    type="button"
                    className="discover-category-button"
                    data-category={category.id}
                    onClick={() => onSelect(category.id)}
                  >
                    <span
                      className={`discover-category-icon${isReturning ? " discover-category-icon-returning" : ""}`}
                    >
                      <Icon size={17} strokeWidth={1.8} data-flight={category.id} aria-hidden />
                    </span>
                    <span className="discover-category-name">{category.name}</span>
                  </button>
                </li>
              );
            })}
          </ul>
        </div>
      ))}
    </nav>
  );
}
