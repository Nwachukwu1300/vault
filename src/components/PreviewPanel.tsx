import { SearchResult } from "../types";
import { Snippet, TypeIcon } from "./SearchResults";

export function formatSize(bytes: number): string {
  const units = ["B", "KB", "MB", "GB"];
  let n = bytes;
  let u = 0;
  while (n >= 1024 && u < units.length - 1) {
    n /= 1024;
    u++;
  }
  return `${u === 0 ? n : n.toFixed(1)} ${units[u]}`;
}

export function formatTimestamp(ms: number): string {
  const total = Math.floor(ms / 1000);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = String(total % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${s}` : `${m}:${s}`;
}

/** What a result's `page` counts, by file type; everything else has pages. */
const PAGE_WORDS: Record<string, string> = { pptx: "Slide", key: "Slide", xlsx: "Sheet", numbers: "Sheet", epub: "Chapter" };

interface PreviewPanelProps {
  result: SearchResult;
  /** The rest of the version stack this file is in; empty when it stands alone. */
  stackmates: SearchResult[];
  /** Other results it could be stacked with by hand. */
  candidates: SearchResult[];
  onOpen: () => void;
  onReveal: () => void;
  onLink: (others: string[], together: boolean) => void;
}

function PreviewPanel({ result: r, stackmates, candidates, onOpen, onReveal, onLink }: PreviewPanelProps) {
  const location =
    r.page != null
      ? `${PAGE_WORDS[r.file_type.toLowerCase()] ?? "Page"} ${r.page}`
      : r.start_ms != null ? `At ${formatTimestamp(r.start_ms)}` : null;
  const rows: [string, string][] = [
    ["Type", r.file_type.toUpperCase()],
    ["Size", formatSize(r.size_bytes)],
    ["Modified", new Date(r.last_modified).toLocaleString()],
    ["Matched by", r.match_kind.replace(/\+/g, ", ")],
  ];

  return (
    <aside className="w-80 shrink-0 border-l border-zinc-200 dark:border-zinc-700 p-6 overflow-y-auto">
      <div className="flex items-start gap-3">
        <span className="mt-0.5 text-zinc-500 dark:text-zinc-400">
          <TypeIcon fileType={r.file_type} />
        </span>
        <h2 className="font-semibold text-zinc-900 dark:text-zinc-100 break-words">{r.file_name}</h2>
      </div>
      <p className="mt-2 text-xs text-zinc-400 dark:text-zinc-500 break-all select-text">{r.file_path}</p>

      <div className="mt-4 flex gap-2">
        <button
          onClick={onOpen}
          className="flex-1 py-2 text-sm font-medium rounded-lg bg-accent text-white hover:opacity-90 transition-opacity"
        >
          Open
        </button>
        <button
          onClick={onReveal}
          className="flex-1 py-2 text-sm font-medium rounded-lg border border-zinc-200 dark:border-zinc-700 text-zinc-700 dark:text-zinc-300 hover:bg-zinc-50 dark:hover:bg-zinc-800 transition-colors"
        >
          Reveal in Finder
        </button>
      </div>

      {r.snippet && (
        <div className="mt-6">
          {location && <p className="text-xs font-medium text-accent mb-1">{location}</p>}
          <Snippet html={r.snippet} />
        </div>
      )}

      <dl className="mt-6 grid grid-cols-[auto_1fr] gap-x-4 gap-y-2 text-sm">
        {rows.map(([k, v]) => (
          <div key={k} className="contents">
            <dt className="text-zinc-400 dark:text-zinc-500">{k}</dt>
            <dd className="text-zinc-700 dark:text-zinc-300">{v}</dd>
          </div>
        ))}
      </dl>

      <div className="mt-6 text-sm">
        {stackmates.length > 0 ? (
          <button
            onClick={() => onLink(stackmates.map((s) => s.file_path), false)}
            className="text-zinc-500 dark:text-zinc-400 underline underline-offset-2 hover:text-zinc-700 dark:hover:text-zinc-200"
          >
            Not a version of the others
          </button>
        ) : (
          candidates.length > 0 && (
            <label className="flex flex-col gap-1 text-zinc-400 dark:text-zinc-500">
              Group with…
              <select
                value=""
                onChange={(e) => e.target.value && onLink([e.target.value], true)}
                className="py-1.5 px-2 rounded-lg border border-zinc-200 dark:border-zinc-700 bg-white dark:bg-zinc-800 text-zinc-700 dark:text-zinc-300"
              >
                <option value="">Choose a file</option>
                {candidates.map((c) => (
                  <option key={c.file_path} value={c.file_path}>
                    {c.file_name}
                  </option>
                ))}
              </select>
            </label>
          )
        )}
      </div>
    </aside>
  );
}

export default PreviewPanel;
