import { useEffect, useRef } from "react";
import { SearchResult } from "../types";
import { AudioIcon, DocumentsIcon, ImagesIcon, VideosIcon } from "./Sidebar";

/** Extensions for the result icons; mirrors the lists in src-tauri/src/files.rs.
 *  Anything else is a document, so new document types need no change here. */
const CATEGORY_TYPES = {
  images: ["jpg", "jpeg", "png", "webp", "heic", "gif", "tif", "tiff", "bmp", "dng", "cr2", "nef"],
  audio: ["mp3", "wav", "m4a", "aac", "flac", "ogg", "oga", "aif", "aiff"],
  videos: ["mp4", "mov"],
} as const;

export function TypeIcon({ fileType }: { fileType: string }) {
  const is = (types: readonly string[]) => types.includes(fileType.toLowerCase());
  if (is(CATEGORY_TYPES.images)) return <ImagesIcon />;
  if (is(CATEGORY_TYPES.audio)) return <AudioIcon />;
  if (is(CATEGORY_TYPES.videos)) return <VideosIcon />;
  return <DocumentsIcon />;
}

const ENTITIES: Record<string, string> = { "&amp;": "&", "&lt;": "<", "&gt;": ">", "&quot;": '"', "&#39;": "'" };
const unescape = (s: string) => s.replace(/&(amp|lt|gt|quot|#39);/g, (e) => ENTITIES[e]);

/** The backend snippet is escaped text with <mark> around matches. Rendered as
 *  React text rather than innerHTML, since it comes from arbitrary file contents. */
export function Snippet({ html, className = "" }: { html: string; className?: string }) {
  // split with a capture group: odd indexes are the marked parts.
  const parts = html.split(/<mark>(.*?)<\/mark>/);
  return (
    <p className={`text-sm text-zinc-600 dark:text-zinc-400 ${className}`}>
      {parts.map((p, i) =>
        i % 2 ? (
          <mark key={i} className="bg-accent-light dark:bg-accent/30 text-inherit rounded-sm px-0.5">
            {unescape(p)}
          </mark>
        ) : (
          unescape(p)
        ),
      )}
    </p>
  );
}

/** One visible row: a stack's lead, or one of its versions when expanded. */
export interface ResultRow {
  result: SearchResult;
  lead: SearchResult;
}

function stackLabel(r: SearchResult): string {
  const n = r.versions.length + 1;
  return r.versions.every((v) => v.same_content) ? `Duplicate ×${n}` : `${n} versions`;
}

interface SearchResultsProps {
  rows: ResultRow[];
  expanded: Set<string>;
  selected: number;
  onSelect: (index: number) => void;
  onOpen: (result: SearchResult) => void;
  onToggle: (lead: SearchResult) => void;
}

function SearchResults({ rows, expanded, selected, onSelect, onOpen, onToggle }: SearchResultsProps) {
  const selectedRef = useRef<HTMLLIElement>(null);
  useEffect(() => {
    selectedRef.current?.scrollIntoView({ block: "nearest" });
  }, [selected]);

  return (
    <ul role="listbox" aria-label="Search results" className="flex flex-col gap-1">
      {rows.map(({ result: r, lead }, i) => (
        <li
          key={r.file_path}
          ref={i === selected ? selectedRef : undefined}
          role="option"
          aria-selected={i === selected}
          title={r.file_path}
          onClick={() => onSelect(i)}
          onDoubleClick={() => onOpen(r)}
          className={`flex gap-3 ${r === lead ? "px-4" : "pl-12 pr-4"} py-3 rounded-xl cursor-default transition-colors duration-100 ${
            i === selected
              ? "bg-accent-light/50 dark:bg-accent/10"
              : "hover:bg-zinc-50 dark:hover:bg-zinc-800/60"
          }`}
        >
          <span className="mt-0.5 text-zinc-500 dark:text-zinc-400 shrink-0">
            <TypeIcon fileType={r.file_type} />
          </span>
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-2">
              <span className="truncate font-medium text-zinc-900 dark:text-zinc-100">{r.file_name}</span>
              <span className="shrink-0 text-[10px] uppercase tracking-wide px-1.5 py-0.5 rounded bg-zinc-100 dark:bg-zinc-800 text-zinc-500 dark:text-zinc-400">
                {r.file_type}
              </span>
              {r !== lead && (
                <span className="shrink-0 text-xs text-zinc-400 dark:text-zinc-500">
                  {r.same_content ? "Exact duplicate" : "Older version"}
                </span>
              )}
              {r === lead && r.versions.length > 0 && (
                <button
                  aria-expanded={expanded.has(r.file_path)}
                  onClick={(e) => {
                    e.stopPropagation();
                    onToggle(r);
                  }}
                  className="shrink-0 ml-auto text-xs px-2 py-0.5 rounded-full border border-zinc-200 dark:border-zinc-700 text-zinc-500 dark:text-zinc-400 hover:bg-zinc-100 dark:hover:bg-zinc-800"
                >
                  {expanded.has(r.file_path) ? "▾" : "▸"} {stackLabel(r)}
                </button>
              )}
            </div>
            {r.snippet && <Snippet html={r.snippet} className="mt-1 line-clamp-2" />}
          </div>
        </li>
      ))}
    </ul>
  );
}

export default SearchResults;
