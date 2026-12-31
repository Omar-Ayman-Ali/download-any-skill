import type { ReactNode } from "react";

interface Props {
  title: string;
  children?: ReactNode;
  /** Usually one Button. */
  action?: ReactNode;
  /** Announces the message to screen readers at once. */
  alert?: boolean;
}

/** Centered message for empty pages and failed loads. */
export const Notice = ({ title, children, action, alert }: Props) => (
  <div className="notice" role={alert ? "alert" : undefined}>
    <h2>{title}</h2>
    {children && <p>{children}</p>}
    {action}
  </div>
);
