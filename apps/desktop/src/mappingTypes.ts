/** Native jargon-mappings v1 transport. UTF-8 ranges are byte offsets, not JS UTF-16 indexes. */
export type MappingKind = "phrase" | "meaning" | "instruction";
interface MappingAlias {
  text: string;
  caseSensitive: boolean;
  allowProtectedWholeSpan: boolean;
}
export interface MappingExample {
  input: string;
  expectedOutput: string | null;
}
export interface MappingDraft {
  label: string;
  aliases: MappingAlias[];
  kind: MappingKind;
  activation: "inline" | "evidence_only" | "explicit_whole_utterance";
  body: string;
  domain: string | null;
  locale: string;
  scope: "personal";
  source: string;
  author: string;
  applicability: string;
  positiveExamples: MappingExample[];
  negativeExamples: MappingExample[];
  approval: "local" | "draft" | "revoked";
  enabled: boolean;
}
export interface VersionRef {
  mappingId: string;
  versionId: string;
  revision: number;
  digest: string;
}
export interface MappingVersion extends VersionRef {
  importedFrom?: VersionRef[];
  schemaVersion: number;
  draft: MappingDraft;
}
export interface LibraryState {
  schemaVersion: number;
  epoch: number;
  entries: MappingVersion[];
}
interface Utf8Range {
  start: number;
  end: number;
}
interface ResolveOptions {
  useMappings: boolean;
  literal: boolean;
  protectedRanges: Utf8Range[];
}
export interface ResolveResult {
  schemaVersion: number;
  libraryEpoch: number;
  normalizationVersion: string;
  original: string;
  mappedText: string;
  applied: {
    version: VersionRef;
    alias: string;
    originalRange: Utf8Range;
    mappedRange: Utf8Range;
    exactBody: string;
  }[];
  meaningEvidence: {
    version: VersionRef;
    originalRange: Utf8Range;
    definition: string;
    label: string;
    applicability: string;
  }[];
  conflicts: { originalRange: Utf8Range; candidates: VersionRef[] }[];
  canAutoInsert: boolean;
}
export interface MappingWrite {
  expectedEpoch: number;
  mappingId: string | null;
  expectedRevision: number | null;
  draft: MappingDraft;
}
export interface DeleteMapping {
  expectedEpoch: number;
  mappingId: string;
  expectedRevision: number;
}
export interface RestoreMapping extends DeleteMapping {
  versionId: string;
}
export interface MappingPreviewRequest {
  mappingId: string | null;
  draft: MappingDraft;
  input: string;
  domain: string | null;
  options: ResolveOptions;
}
export interface MappingPreview {
  result: ResolveResult;
  warnings: { code: string; message: string }[];
}
