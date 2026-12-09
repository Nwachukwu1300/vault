export interface AppConfig {
  folders: string[];
  onboarding_complete: boolean;
  pause_on_battery: boolean;
}

export interface ScanResult {
  documents: number;
  images: number;
  audio: number;
  videos: number;
  total: number;
  estimated_time: string;
  estimated_index_bytes: number;
}

export type FileCategory = "documents" | "images" | "audio" | "videos";

export interface IndexingProgress {
  is_indexing: boolean;
  is_paused: boolean;
  /** Paused automatically because the Mac is on battery. */
  paused_on_battery: boolean;
  current_category: FileCategory | null;
  documents_total: number;
  documents_done: number;
  images_total: number;
  images_done: number;
  audio_total: number;
  audio_done: number;
  videos_total: number;
  videos_done: number;
  current_file: string | null;
  last_error: string | null;
}

export interface ModelStatus {
  ready: boolean;
  total_bytes: number;
  missing_bytes: number;
}

export interface DownloadProgress {
  file: string;
  downloaded_bytes: number;
  total_bytes: number;
}

/** Mirrors `SearchResult` in src-tauri/src/search.rs. */
export interface SearchResult {
  file_path: string;
  file_name: string;
  /** File extension, e.g. "pdf". */
  file_type: string;
  size_bytes: number;
  /** Unix milliseconds. */
  last_modified: number;
  score: number;
  /** "filename", "keyword", "semantic", or a mix like "keyword+semantic". */
  match_kind: string;
  /** HTML-escaped by the backend, with matches in <mark>; safe to render. */
  snippet: string;
  page: number | null;
  start_ms: number | null;
  /** Other versions and copies of this file, newest first. */
  versions: SearchResult[];
  /** A version with the same bytes as the file it is listed under. */
  same_content: boolean;
}
