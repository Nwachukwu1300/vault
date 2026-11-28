import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AppConfig } from "../types";

interface SettingsMenuProps {
  onSignOut: () => void;
  onReindex: () => void;
}

function SettingsMenu({ onSignOut, onReindex }: SettingsMenuProps) {
  const [isOpen, setIsOpen] = useState(false);
  const [isResetting, setIsResetting] = useState(false);
  const [isClearing, setIsClearing] = useState(false);
  const [pauseOnBattery, setPauseOnBattery] = useState(true);

  useEffect(() => {
    if (!isOpen) return;
    invoke<AppConfig | null>("load_config")
      .then((c) => c && setPauseOnBattery(c.pause_on_battery))
      .catch((e) => console.error("Failed to load settings:", e));
  }, [isOpen]);

  const togglePauseOnBattery = async (enabled: boolean) => {
    setPauseOnBattery(enabled);
    try {
      await invoke("set_pause_on_battery", { enabled });
    } catch (error) {
      console.error("Failed to save setting:", error);
      setPauseOnBattery(!enabled);
    }
  };

  const handleSignOut = async () => {
    if (confirm("Reset Vault? This deletes your settings and your index. Your files are not touched.")) {
      setIsResetting(true);
      try {
        await invoke("reset_app");
        onSignOut();
      } catch (error) {
        console.error("Failed to reset app:", error);
        alert("Could not reset Vault. Please try again.");
      } finally {
        setIsResetting(false);
        setIsOpen(false);
      }
    }
  };

  const handleClearAndReindex = async () => {
    if (confirm("Clear index and re-scan folders? This will delete all indexed data.")) {
      setIsClearing(true);
      try {
        await invoke("clear_index");
        onReindex();
      } catch (error) {
        console.error("Failed to clear index:", error);
        alert("Failed to clear index. Please try again.");
      } finally {
        setIsClearing(false);
        setIsOpen(false);
      }
    }
  };

  return (
    <div className="relative">
      <button
        onClick={() => setIsOpen(!isOpen)}
        className="p-2 rounded-lg hover:bg-zinc-100 dark:hover:bg-zinc-800 transition-colors"
        title="Settings"
      >
        <svg
          width="20"
          height="20"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth="2"
          strokeLinecap="round"
          strokeLinejoin="round"
          className="text-zinc-500 dark:text-zinc-400"
        >
          <circle cx="12" cy="12" r="3" />
          <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1 0 2.83 2 2 0 0 1-2.83 0l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-2 2 2 2 0 0 1-2-2v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83 0 2 2 0 0 1 0-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1-2-2 2 2 0 0 1 2-2h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 0-2.83 2 2 0 0 1 2.83 0l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 2-2 2 2 0 0 1 2 2v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 0 2 2 0 0 1 0 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 2 2 2 2 0 0 1-2 2h-.09a1.65 1.65 0 0 0-1.51 1z" />
        </svg>
      </button>

      {isOpen && (
        <>
          {/* Backdrop */}
          <div
            className="fixed inset-0 z-40"
            onClick={() => setIsOpen(false)}
          />

          {/* Menu */}
          <div className="absolute right-0 mt-2 w-56 bg-white dark:bg-zinc-800 rounded-xl border border-zinc-200 dark:border-zinc-700 shadow-lg z-50 overflow-hidden">
            <div className="p-1">
              <label className="w-full flex items-center gap-3 px-3 py-2.5 text-sm text-zinc-700 dark:text-zinc-300 hover:bg-zinc-100 dark:hover:bg-zinc-700 rounded-lg transition-colors cursor-pointer">
                <input
                  type="checkbox"
                  checked={pauseOnBattery}
                  onChange={(e) => togglePauseOnBattery(e.target.checked)}
                  className="h-4 w-4 accent-accent"
                />
                <span>Pause indexing on battery</span>
              </label>

              <button
                onClick={handleClearAndReindex}
                disabled={isClearing}
                className="w-full flex items-center gap-3 px-3 py-2.5 text-left text-sm text-zinc-700 dark:text-zinc-300 hover:bg-zinc-100 dark:hover:bg-zinc-700 rounded-lg transition-colors disabled:opacity-50"
              >
                {isClearing ? (
                  <div className="animate-spin h-4 w-4 border-2 border-accent border-t-transparent rounded-full" />
                ) : (
                  <svg
                    width="16"
                    height="16"
                    viewBox="0 0 24 24"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth="2"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                  >
                    <polyline points="23 4 23 10 17 10" />
                    <polyline points="1 20 1 14 7 14" />
                    <path d="M3.51 9a9 9 0 0 1 14.85-3.36L23 10M1 14l4.64 4.36A9 9 0 0 0 20.49 15" />
                  </svg>
                )}
                <span>Re-index files</span>
              </button>

              <div className="my-1 border-t border-zinc-200 dark:border-zinc-700" />

              <button
                onClick={handleSignOut}
                disabled={isResetting}
                className="w-full flex items-center gap-3 px-3 py-2.5 text-left text-sm text-red-600 dark:text-red-400 hover:bg-red-50 dark:hover:bg-red-900/20 rounded-lg transition-colors disabled:opacity-50"
              >
                {isResetting ? (
                  <div className="animate-spin h-4 w-4 border-2 border-red-500 border-t-transparent rounded-full" />
                ) : (
                  <svg
                    width="16"
                    height="16"
                    viewBox="0 0 24 24"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth="2"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                  >
                    <path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4" />
                    <polyline points="16 17 21 12 16 7" />
                    <line x1="21" y1="12" x2="9" y2="12" />
                  </svg>
                )}
                <span>Reset Vault</span>
              </button>
            </div>
          </div>
        </>
      )}
    </div>
  );
}

export default SettingsMenu;
