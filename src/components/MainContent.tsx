import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { FileCategory } from "../App";
import { SearchResult } from "../types";
import SearchBar from "./SearchBar";
import SearchResults, { ResultRow } from "./SearchResults";
import PreviewPanel from "./PreviewPanel";
import StatusIndicator from "./StatusIndicator";
import SettingsMenu from "./SettingsMenu";

const DEBOUNCE_MS = 200;

interface MainContentProps {
  activeCategory: FileCategory;
  isIndexing?: boolean;
  /** Files still waiting to be indexed. */
  remaining?: number;
  pausedOnBattery?: boolean;
  indexingComplete?: boolean;
  onSignOut: () => void;
  onReindex: () => void;
}

function MainContent({
  activeCategory,
  isIndexing = false,
  remaining = 0,
  pausedOnBattery = false,
  indexingComplete = false,
  onSignOut,
  onReindex,
}: MainContentProps) {
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<SearchResult[]>([]);
  const [selected, setSelected] = useState(-1);
  // Leads (by path) whose version stacks are open.
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  // Bumped to search again after the user splits or merges a stack.
  const [refresh, setRefresh] = useState(0);
  const [searching, setSearching] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Open/reveal failures: shown above the results without hiding them.
  const [actionError, setActionError] = useState<string | null>(null);
  // The query the shown results belong to, so "no results" never shows for
  // a query that hasn't come back yet.
  const [resultsFor, setResultsFor] = useState("");
  const latestRequest = useRef(0);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    const q = query.trim();
    const id = ++latestRequest.current;
    if (!q) {
      setResults([]);
      setResultsFor("");
      setSelected(-1);
      setSearching(false);
      setError(null);
      return;
    }
    const timer = setTimeout(async () => {
      setSearching(true);
      try {
        const category = activeCategory === "all" ? null : activeCategory;
        const found = await invoke<SearchResult[]>("search", { query: q, category, limit: 30 });
        // invoke can't be cancelled; a newer request supersedes this one.
        if (id !== latestRequest.current) return;
        setResults(found);
        setExpanded(new Set());
        setResultsFor(q);
        setSelected(found.length > 0 ? 0 : -1);
        setError(null);
      } catch (e) {
        if (id !== latestRequest.current) return;
        setError(String(e));
      } finally {
        if (id === latestRequest.current) setSearching(false);
      }
    }, DEBOUNCE_MS);
    return () => clearTimeout(timer);
  }, [query, activeCategory, refresh]);

  const run = async (command: "open_file" | "reveal_in_finder", r: SearchResult) => {
    setActionError(null);
    try {
      await invoke(command, { path: r.file_path });
    } catch (e) {
      setActionError(String(e));
    }
  };

  const link = async (path: string, others: string[], together: boolean) => {
    setActionError(null);
    try {
      await invoke("link_versions", { path, others, together });
      setRefresh((n) => n + 1);
    } catch (e) {
      setActionError(String(e));
    }
  };

  const rows: ResultRow[] = results.flatMap((r) => [
    { result: r, lead: r },
    ...(expanded.has(r.file_path) ? r.versions.map((v) => ({ result: v, lead: r })) : []),
  ]);

  const toggle = (lead: SearchResult) => {
    const next = new Set(expanded);
    if (!next.delete(lead.file_path)) next.add(lead.file_path);
    setExpanded(next);
    // Rows above the lead don't change, so its index stays valid.
    setSelected(rows.findIndex((row) => row.result === lead));
  };

  // Read the latest state from the keydown handler without re-subscribing.
  const keyState = useRef({ rows, selected });
  keyState.current = { rows, selected };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const { rows, selected } = keyState.current;
      const current = rows[selected]?.result;
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        if (rows.length === 0) return;
        e.preventDefault();
        const step = e.key === "ArrowDown" ? 1 : -1;
        setSelected(Math.min(rows.length - 1, Math.max(0, selected + step)));
      } else if (e.key === "Enter" && current && !(e.target instanceof HTMLButtonElement)) {
        e.preventDefault();
        run(e.metaKey ? "reveal_in_finder" : "open_file", current);
      } else if (e.key === "Escape") {
        setQuery("");
        inputRef.current?.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const q = query.trim();
  const currentRow = rows[selected];
  const current = currentRow?.result;
  const stack = currentRow ? [currentRow.lead, ...currentRow.lead.versions] : [];
  let message: string | null = null;
  if (error) message = error;
  else if (!q) message = indexingComplete || isIndexing ? "Start typing to search your files." : "Your files aren't indexed yet.";
  else if (resultsFor === q && results.length === 0) message = `No files match "${q}".`;

  return (
    <main className="flex-1 flex flex-col min-w-0 bg-white dark:bg-zinc-900">
      <header className="flex items-start justify-between px-8 pt-8">
        <div className="flex-1">
          <SearchBar value={query} onChange={setQuery} inputRef={inputRef} isSearching={searching} />
          {actionError && (
            <p className="max-w-3xl mx-auto mt-2 text-xs text-red-500" role="alert">
              {actionError}
            </p>
          )}
          {isIndexing && q && (
            <p className="max-w-3xl mx-auto mt-2 text-xs text-zinc-400 dark:text-zinc-500">
              Still indexing, results may be incomplete.
            </p>
          )}
        </div>
        <div className="ml-6 pt-2 flex items-center gap-4">
          <StatusIndicator
            isIndexing={isIndexing}
            remaining={remaining}
            pausedOnBattery={pausedOnBattery}
            indexingComplete={indexingComplete}
          />
          <SettingsMenu onSignOut={onSignOut} onReindex={onReindex} />
        </div>
      </header>

      <div className="flex-1 flex min-h-0 mt-6">
        <div className="flex-1 min-w-0 overflow-y-auto px-8 pb-8">
          {message ? (
            <div className="h-full flex items-center justify-center">
              <p className={`text-sm ${error ? "text-red-500" : "text-zinc-400 dark:text-zinc-500"}`} role="status">
                {message}
              </p>
            </div>
          ) : (
            <div className="max-w-3xl mx-auto">
              <SearchResults
                rows={rows}
                expanded={expanded}
                selected={selected}
                onSelect={setSelected}
                onOpen={(r) => run("open_file", r)}
                onToggle={toggle}
              />
            </div>
          )}
        </div>
        {current && !message && (
          <PreviewPanel
            result={current}
            stackmates={stack.length > 1 ? stack.filter((s) => s !== current) : []}
            candidates={results.filter((r) => r !== currentRow.lead)}
            onOpen={() => run("open_file", current)}
            onReveal={() => run("reveal_in_finder", current)}
            onLink={(others, together) => link(current.file_path, others, together)}
          />
        )}
      </div>
    </main>
  );
}

export default MainContent;
