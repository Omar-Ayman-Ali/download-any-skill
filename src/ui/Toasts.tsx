import { CircleAlert, CircleCheck, X } from "lucide-react";
import { useEffect, useState } from "react";
import { Button } from "./Button";

export interface Toast {
  id: number;
  tone: "success" | "warning" | "error";
  text: string;
}

const SHOWN_MS = 4000;
/** As long as the exit in ui.css. */
const LEAVING_MS = 200;

export const Toasts = ({ toasts, dismiss }: { toasts: Toast[]; dismiss(id: number): void }) => (
  <div className="toasts" role="status">
    {toasts.map((toast) => (
      <Item key={toast.id} toast={toast} dismiss={dismiss} />
    ))}
  </div>
);

function Item({ toast, dismiss }: { toast: Toast; dismiss(id: number): void }) {
  const [leaving, setLeaving] = useState(false);
  useEffect(() => {
    // Problems stay until dismissed so they can be read.
    if (!leaving && toast.tone !== "success") return;
    const timer = leaving
      ? setTimeout(() => dismiss(toast.id), LEAVING_MS)
      : setTimeout(() => setLeaving(true), SHOWN_MS);
    return () => clearTimeout(timer);
  }, [toast, dismiss, leaving]);
  const Icon = toast.tone === "success" ? CircleCheck : CircleAlert;
  return (
    <div className={`toast-slot ${leaving ? "toast-leaving" : ""}`}>
      <div className="toast-room">
        <div className={`toast toast-${toast.tone}`}>
          <Icon size={17} aria-hidden />
          <span>{toast.text}</span>
          <Button variant="ghost" size="small" icon aria-label="Dismiss" onClick={() => setLeaving(true)}>
            <X size={15} aria-hidden />
          </Button>
        </div>
      </div>
    </div>
  );
}
