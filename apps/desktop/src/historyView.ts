/** Props-only wire shapes. Native history contracts remain the source of authority. */
export type HistoryRetentionView = "one_day" | "seven_days" | "thirty_days";
type HistoryKindView =
  | "cleaned"
  | "context_changed"
  | "original"
  | "mapped"
  | "proposed"
  | "user_edit"
  | "exact_expansion"
  | "restored";
interface HistoryIdentityView {
  session_id: string;
  generation: number;
  revision_id: number;
}
interface HistorySummaryView {
  id: string;
  identity: HistoryIdentityView;
  source:
    | "captured_speech"
    | "selected_code_phrase"
    | "restored_history"
    | "selection";
  revision_kind: HistoryKindView;
  source_revision: HistoryIdentityView | null;
  restored_from_history_id: string | null;
  completed_at_ms: number;
  expires_at_ms: number;
  /** The model request that produced this text carried a window screenshot. */
  screenshot: boolean;
  /** First-line preview from the native list; empty when unavailable. */
  snippet?: string;
}
interface HistoryRecordView {
  summary: HistorySummaryView;
  text: string;
}
interface HistoryStatusView {
  enabled: boolean;
  retention: HistoryRetentionView;
  effective_max_age_ms: number;
  generation: number;
  count: number;
  clock_rollback: boolean;
}
export interface HistoryPageProps {
  /** Root changes on privacy epoch, native generation or profile change. */
  viewKey: string;
  status: HistoryStatusView;
  entries: HistorySummaryView[];
  selected: HistoryRecordView | null;
  hasMore: boolean;
  busy: boolean;
  available: boolean;
  policyAllowsHistory: boolean;
  policyMessage?: string;
  onRefresh?: () => void;
  errorMessage?: string;
  statusMessage?: string;
  onEnable: () => void;
  onDisableAndDelete: () => void;
  onRetentionChange: (retention: HistoryRetentionView) => void;
  onInspect: (id: string) => void;
  onDelete: (id: string) => void;
  onDeleteAll: () => void;
  onExportSelected: (ids: string[]) => void;
  onRestoreToReview: (id: string) => void;
  onLoadMore: () => void;
  /** Copies the full saved text; resolves true when it reached the clipboard. */
  onCopy: (id: string) => Promise<boolean>;
}
