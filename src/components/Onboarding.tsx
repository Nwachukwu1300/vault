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

// Horizontal logo from docs/brand/vault-logo-horizontal-artifact.svg, inlined because the CSP blocks data: images.
const VaultLogo = ({ className }: { className?: string }) => (
  <svg
    viewBox="0 -25.27 598.3 150.44"
    className={className}
    fill="currentColor"
    fillRule="evenodd"
    role="img"
    aria-label="Vault"
  >
    <g transform="translate(0 -25) scale(0.164835)">
      <path d="M 341.333 0 L 0 0 L 341.333 910.222 L 682.667 910.222 L 1024 0 L 682.667 0 L 607.667 200 C 549.885 160.889 474.115 160.889 416.333 200 L 341.333 0 Z M 621.693 682.667 L 558.105 445.351 C 607.25 423.568 634.444 370.361 623.311 317.77 C 612.178 265.179 565.757 227.556 512 227.556 C 458.243 227.556 411.822 265.179 400.689 317.77 C 389.556 370.361 416.75 423.568 465.895 445.351 L 402.307 682.667 L 621.693 682.667 Z" />
    </g>
    <g transform="translate(218.791 0) scale(0.37037)">
      <path d="M 0 0.118 C 13.333 42.488 28.205 84.572 41.087 127.158 C 55.251 173.974 69.28 220.968 84.505 267.437 L 184.808 267.437 L 278.008 0.099 C 277.722 0.095 277.442 0 277.156 0 L 189.746 0 L 134.864 178.909 C 119.651 119.301 104.161 59.435 87.481 0.113 L 0.797 0.006 C 0.529 0.006 0.268 0.116 0 0.118 Z" />
      <path d="M 764.881 267.411 L 764.881 0 L 841.033 0 L 841.033 267.433 L 764.881 267.411 Z" />
      <path d="M 894.545 3.209 L 893.876 74.634 L 861.401 74.808 C 861.383 75.082 861.241 75.345 861.241 75.621 L 861.241 133.007 C 864.933 133.098 868.697 133.108 872.473 133.119 C 879.714 133.139 886.996 133.16 893.886 133.745 L 893.886 267.437 L 969.185 267.437 L 969.185 133.583 L 1023.467 133.486 L 1024 75.299 L 969.545 74.796 L 969.179 3.596 L 894.545 3.209 Z" />
      <path d="M 418.984 247.832 C 418.994 248.083 419.136 248.318 419.136 248.57 L 419.136 267.36 L 495.335 267.435 L 495.846 74.796 L 419.371 74.796 C 419.117 77.986 419.117 81.452 419.118 84.902 L 419.118 84.904 C 419.118 88.013 419.119 91.109 418.933 93.98 C 400.296 81.02 380.766 73.991 357.916 73.991 C 304.326 73.991 255.596 116.037 255.596 171.41 C 255.596 229.185 299.101 268.905 355.883 268.905 C 380.575 268.905 398.926 261.702 418.984 247.832 Z M 324.718 171.831 C 327.169 194.295 341.42 211.061 365.338 211.061 C 387.162 211.061 407.104 194.559 407.104 171.91 C 407.104 150.03 387.971 132.314 366.425 132.314 C 342.347 132.314 327.368 148.986 324.718 171.831 Z" />
      <path d="M 523.386 74.796 L 522.829 187.618 C 522.829 193.152 525.053 200.683 526.845 206.114 C 540.9 248.748 581.555 269.9 624.606 269.9 C 667.969 269.9 707.322 257.844 727.483 215.969 C 731.881 206.834 735.814 194.693 735.814 184.597 L 735.814 75.611 C 735.814 75.331 735.603 75.076 735.586 74.796 L 658.096 74.796 L 657.494 182.185 C 657.494 183.409 656.521 185.848 656.205 187.285 C 653.366 200.248 642.004 209.267 628.731 209.267 C 616.026 209.267 605.124 200.704 601.768 188.467 C 601.406 187.147 600.319 184.512 600.319 183.397 L 600.319 74.851 C 599.993 74.843 599.668 74.796 599.342 74.796 L 523.386 74.796 Z" />
    </g>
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
        <h1 className="mb-8">
          <VaultLogo className="h-12 mx-auto text-accent dark:text-white" />
        </h1>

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
