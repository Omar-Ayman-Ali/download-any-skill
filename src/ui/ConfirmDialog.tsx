import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { Button } from "./Button";

export interface ConfirmRequest {
  id: number;
  title: string;
  body: string;
  /** Shown as a list of paths. */
  details?: string[];
  confirm: string;
  danger?: boolean;
  answer(accepted: boolean): void;
}

/** As long as the exit in ui.css. */
const LEAVING_MS = 120;

export function ConfirmDialog({ request }: { request: ConfirmRequest }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [accepted, setAccepted] = useState<boolean | null>(null);
  const leaving = accepted !== null;
  // The first answer counts. A second click while it leaves changes nothing.
  const choose = (choice: boolean) => setAccepted((made) => made ?? choice);
  const title = useId();
  const body = useId();
  useLayoutEffect(() => {
    const element = dialog.current;
    element?.showModal?.();
    // Closing, not just removing, gives focus back to where it was.
    return () => element?.close?.();
  }, []);
  useEffect(() => {
    if (accepted === null) return;
    const timer = setTimeout(() => request.answer(accepted), LEAVING_MS);
    return () => clearTimeout(timer);
  }, [accepted, request]);
  return (
    <dialog
      ref={dialog}
      className={`dialog ${leaving ? "dialog-leaving" : ""}`}
      aria-labelledby={title}
      aria-describedby={body}
      onCancel={(event) => {
        event.preventDefault();
        choose(false);
      }}
    >
      <h2 id={title}>{request.title}</h2>
      <p id={body}>{request.body}</p>
      {request.details && (
        <ul>
          {request.details.map((detail) => (
            <li key={detail}>{detail}</li>
          ))}
        </ul>
      )}
      <div className="dialog-actions">
        <Button autoFocus onClick={() => choose(false)}>
          Cancel
        </Button>
        <Button variant={request.danger ? "danger" : "primary"} onClick={() => choose(true)}>
          {request.confirm}
        </Button>
      </div>
    </dialog>
  );
}
