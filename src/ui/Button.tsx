import type { ButtonHTMLAttributes } from "react";

interface Props extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: "primary" | "secondary" | "ghost" | "danger";
  size?: "small" | "medium";
  /** Square button. Give it an `aria-label`. */
  icon?: boolean;
}

export function Button({ variant = "secondary", size = "medium", icon, className = "", ...rest }: Props) {
  return (
    <button
      type="button"
      className={`button button-${variant} button-${size} ${icon ? "button-icon" : ""} ${className}`}
      {...rest}
    />
  );
}
