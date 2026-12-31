import type { ReactNode } from "react";

interface Props {
  tone?: "neutral" | "good" | "warn" | "bad";
  title?: string;
  children: ReactNode;
}

export const Badge = ({ tone = "neutral", title, children }: Props) => (
  <span className={`badge badge-${tone}`} title={title}>
    {children}
  </span>
);
