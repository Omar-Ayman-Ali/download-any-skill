import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { useApp } from "../lib/app-state";

const plugins = [remarkGfm];

/** Shows text written by strangers: no raw HTML, no images, and links open in the browser. */
export function Markdown({ text }: { text: string }) {
  const { api, notify } = useApp();
  return (
    <div className="markdown">
      <ReactMarkdown
        remarkPlugins={plugins}
        disallowedElements={["img"]}
        components={{
          a: ({ href, children }) =>
            href?.startsWith("https://") ? (
              <a
                href={href}
                onClick={(event) => {
                  event.preventDefault();
                  api.openUrl(href).catch(() => notify({ tone: "error", text: "Could not open that link" }));
                }}
              >
                {children}
              </a>
            ) : (
              <span>{children}</span>
            ),
          table: ({ children }) => (
            <div className="markdown-table">
              <table>{children}</table>
            </div>
          ),
        }}
      >
        {text}
      </ReactMarkdown>
    </div>
  );
}
