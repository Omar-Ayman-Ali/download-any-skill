import { Check, Download } from "lucide-react";
import { useState } from "react";
import { useApp } from "../lib/app-state";
import type { SkillRef } from "../lib/types";
import { Button } from "./Button";
import { Spinner } from "./Spinner";

interface Props {
  skill: SkillRef;
  name: string;
  size?: "small" | "medium";
}

/**
 * The one-click install. It stays the same button in every state, so it keeps
 * keyboard focus, and the same width, so rows do not jump.
 */
export function InstallButton({ skill, name, size = "small" }: Props) {
  const { statusOf, install } = useApp();
  const states = {
    idle: { label: `Install ${name}`, icon: <Download size={15} aria-hidden />, text: "Install" },
    installing: { label: `Installing ${name}`, icon: <Spinner />, text: "Installing" },
    installed: { label: `${name} is installed`, icon: <Check size={15} aria-hidden />, text: "Installed" },
  };
  const status = statusOf(skill);
  const { label, icon, text } = states[status];
  // Only a change is animated, not a button that has just appeared.
  const [first] = useState(status);
  const [changed, setChanged] = useState(false);
  if (status !== first && !changed) setChanged(true);
  return (
    <Button
      variant={status === "installed" ? "ghost" : "primary"}
      size={size}
      className={`install-${size} ${status === "installed" ? "install-done" : ""}`}
      aria-label={label}
      aria-disabled={status !== "idle"}
      aria-busy={status === "installing"}
      onClick={() => {
        if (status === "idle") void install(skill, name);
      }}
    >
      <span key={status} className={`install-state ${changed ? "install-changed" : ""}`}>
        {icon}
        {text}
      </span>
    </Button>
  );
}
