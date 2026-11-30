import type {
  MappingKind,
  MappingPreviewRequest,
  ResolveResult,
  VersionRef,
} from "./mappingTypes";
interface CodePhraseCandidate {
  version: VersionRef;
  kind: MappingKind;
  label: string;
  alias: string;
  body: string;
  scope: "personal";
  domain: string | null;
  source: string;
  author: string;
}
export interface CodePhraseResult {
  schemaVersion: number;
  libraryEpoch: number;
  normalizationVersion: string;
  outcome: "unchanged" | "conflict" | "review";
  original: string;
  mappedText: string;
  trigger: string | null;
  expanded: ResolveResult["applied"][number] | null;
  candidates: CodePhraseCandidate[];
  mustReview: boolean;
  canAutoInsert: boolean;
}
export interface CodePhrasePreview {
  result: CodePhraseResult;
  warnings: { code: string; message: string }[];
}
export type CodePhrasePreviewRequest = MappingPreviewRequest;
