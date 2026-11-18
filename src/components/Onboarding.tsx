import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";

interface OnboardingProps {
  onComplete: () => void;
}

const FolderPlusIcon = () => (
  <svg
    width="18"
    height="18"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.5"
    strokeLinecap="round"
    strokeLinejoin="round"
  >
    <path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z" />
    <line x1="12" y1="11" x2="12" y2="17" />
    <line x1="9" y1="14" x2="15" y2="14" />
  </svg>
);

const XIcon = () => (
  <svg
    width="14"
    height="14"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    strokeWidth="2"
    strokeLinecap="round"
    strokeLinejoin="round"
  >
    <line x1="18" y1="6" x2="6" y2="18" />
    <line x1="6" y1="6" x2="18" y2="18" />
  </svg>
);

function Onboarding({ onComplete }: OnboardingProps) {
  const [folders, setFolders] = useState<string[]>([]);
  const [isAddingFolder, setIsAddingFolder] = useState(false);

  const handleAddFolder = async () => {
    setIsAddingFolder(true);
    try {
      const folder = await invoke<string | null>("pick_folder");
      if (folder && !folders.includes(folder)) {
        setFolders([...folders, folder]);
      }
    } catch (error) {
      console.error("Failed to pick folder:", error);
    } finally {
      setIsAddingFolder(false);
    }
  };

  const handleRemoveFolder = (folderToRemove: string) => {
    setFolders(folders.filter((f) => f !== folderToRemove));
  };

  const handleGetStarted = async () => {
    try {
      await invoke("save_config", { folders });
      onComplete();
    } catch (error) {
      console.error("Failed to save config:", error);
    }
  };

  const canGetStarted = folders.length > 0;

  return (
    <div className="min-h-screen bg-zinc-50 dark:bg-zinc-900 flex items-center justify-center p-8">
      <div className="w-full max-w-lg bg-white dark:bg-zinc-800 rounded-2xl border border-zinc-200 dark:border-zinc-700 p-8 shadow-sm">
        {/* Wordmark */}
        <div className="text-center mb-8">
          <h1 className="text-3xl font-semibold text-zinc-900 dark:text-zinc-100 tracking-tight">
            Vault
          </h1>
          <div className="w-10 h-1 bg-accent mx-auto mt-2 rounded-full" />
        </div>

        <p className="text-center text-zinc-600 dark:text-zinc-400 mb-8">
          Find any file by describing what is inside it. Vault reads your files
          on this Mac and nothing leaves it. No account, no API key.
        </p>

        {/* Folder selection */}
        <div className="mb-8">
            <div className="flex items-center gap-2 mb-3">
                <span className="font-medium text-zinc-900 dark:text-zinc-100">
                Choose folders to index
              </span>
            </div>

            {/* Selected folders */}
            <div className="mb-3 min-h-[52px] p-3 border border-dashed border-zinc-300 dark:border-zinc-600 rounded-lg">
              {folders.length === 0 ? (
                <p className="text-sm text-zinc-400 dark:text-zinc-500 text-center">
                  No folders selected
                </p>
              ) : (
                <div className="flex flex-wrap gap-2">
                  {folders.map((folder) => (
                    <div
                      key={folder}
                      className="flex items-center gap-2 px-3 py-1.5 bg-zinc-100 dark:bg-zinc-700 rounded-md text-sm text-zinc-700 dark:text-zinc-300"
                    >
                      <span className="truncate max-w-[200px]" title={folder}>
                        {folder.split("/").pop() || folder}
                      </span>
                      <button
                        onClick={() => handleRemoveFolder(folder)}
                        className="text-zinc-400 hover:text-zinc-600 dark:hover:text-zinc-200 transition-colors"
                      >
                        <XIcon />
                      </button>
                    </div>
                  ))}
                </div>
              )}
            </div>

            <button
              onClick={handleAddFolder}
              disabled={isAddingFolder}
              className="w-full py-3 px-4 border border-zinc-200 dark:border-zinc-600 rounded-lg text-sm font-medium text-zinc-700 dark:text-zinc-300 hover:bg-zinc-50 dark:hover:bg-zinc-700 transition-colors flex items-center justify-center gap-2 disabled:opacity-50"
            >
              <FolderPlusIcon />
              Add Folder
            </button>
          </div>

        {/* Get Started Button */}
        <button
          onClick={handleGetStarted}
          disabled={!canGetStarted}
          className="w-full py-4 bg-accent hover:bg-accent-dark text-white font-medium rounded-xl transition-colors disabled:opacity-50 disabled:cursor-not-allowed"
        >
          Get Started
        </button>
      </div>
    </div>
  );
}

export default Onboarding;
