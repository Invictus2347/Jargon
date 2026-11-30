import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { useForegroundRefresh } from "./useForegroundRefresh";
import { setVisibleInterval } from "./visibleInterval";
import { keepIfSame } from "./stable";
import { isContextualSession } from "./contextualSession";
import { effectiveSessionPreferences } from "./sessionEntry";
import { effectiveRole } from "./roleUse";
import { useProfileReply } from "./useProfileReply";
import { outputCommand, sameOutputSession } from "./insertion-ipc";
import type { OutputCommand, OutputView } from "./insertion-ipc";
import type { CodePhraseResult } from "./codePhraseTypes";
import type { LibraryState } from "./mappingTypes";
import { loadLibrary, phraseState } from "./ipc";
import { shellStatus } from "./shellIpc";
import type { ShellStatus } from "./shellIpc";
import { restoreDefault } from "./providers-default";
import { rememberTrusted, typingBlocked } from "./accessibilityHealth";
import { readiness } from "./readiness";
import { healthRows } from "./setupHealth";
import { setKeyLabels } from "./shortcut";
import type { SetupPermissions } from "./FirstRun";
import { dictate, devices, modelCommand } from "./dictation-ipc";
import type { InputDevice, ModelProgress, SpeechState } from "./dictation-ipc";
import { commandSetup } from "./commandSetup";
import type {
  CaptureMeter,
  DictationCommand,
  DictationSnapshot,
  Preferences,
} from "./generated/contracts";
import { settingsCommand } from "./settingsIpc";
import type { SettingsSnapshot } from "./settingsIpc";
import type { Page } from "./pages/navigation";
import { useSessionKey } from "./useSessionKey";
/** Everything the settings window shares across pages: the native snapshots it
 *  mirrors, the commands that change them, and the page the user is on. */
export function useAppState() {
  useEffect(() => {
    void restoreDefault();
  }, []);
  const [page, setPage] = useState<Page>("General");
  const [screenContextOpen, setScreenContextOpen] = useState(0);
  // Bumped by the vision error's fix: the Models page then marks the model that reads images.
  const [highlightVision, setHighlightVision] = useState(0);
  const [scrolled, setScrolled] = useState(false);
  const [showSetup, setShowSetup] = useState(() => {
    try {
      return localStorage.getItem("jargon.first-run.v1") !== "complete";
    } catch {
      return true;
    }
  });
  const [permissions, setPermissions] = useState<SetupPermissions | null>(null);
  const [library, setLibrary] = useState<LibraryState | null>(null);
  const [libraryError, setLibraryError] = useState<string | null>(null);
  const [privacyEpoch, setPrivacyEpoch] = useState(0);
  const [historyHidden, setHistoryHidden] = useState(false);
  const latestPrivacyEpoch = useRef(0);
  const recoveringPrivacy = useRef(false);
  const [phrase, setPhrase] = useState<CodePhraseResult | null>(null);
  const [shell, setShell] = useState<ShellStatus | null>(null);
  // Keycaps follow the keyboard layout the native shell reports.
  const acceptShell = useCallback((next: ShellStatus) => {
    setKeyLabels(next.key_labels);
    setShell(keepIfSame(next));
  }, []);
  const refreshLibrary = useCallback(async () => {
    try {
      setLibrary(await loadLibrary());
      setLibraryError(null);
    } catch (e) {
      setLibraryError(String(e));
    }
  }, []);
  const [snapshot, setSnapshot] = useState<DictationSnapshot | null>(null);
  const latest = useRef<DictationSnapshot | null>(null);
  const [output, setOutput] = useState<OutputView | null>(null);
  const acceptOutput = useCallback((next: OutputView) => {
    if (
      !sameOutputSession(latest.current?.session, next.session) ||
      latest.current?.phase !== "ready"
    )
      return;
    setOutput((old) =>
      old &&
      sameOutputSession(old.session, next.session) &&
      old.output_revision > next.output_revision
        ? old
        : next,
    );
  }, []);
  const sessionKey = useSessionKey(snapshot?.session);
  useEffect(() => {
    setOutput(null);
    if (snapshot?.phase === "ready" && sessionKey) {
      void outputCommand<OutputView>({ kind: "get", session: sessionKey })
        .then(acceptOutput)
        .catch(() => {});
    }
  }, [sessionKey, snapshot?.phase, acceptOutput]);
  const [settings, setSettingsValue] = useState<SettingsSnapshot | null>(null);
  const [profileReply, setProfileReply] = useProfileReply(
    privacyEpoch,
    `${settings?.preferences.mapping_domain ?? ""}:${settings?.revision ?? 0}`,
  );
  const latestSettings = useRef<SettingsSnapshot | null>(null);
  const setSettings = useCallback((next: SettingsSnapshot) => {
    if (
      !latestSettings.current ||
      next.revision >= latestSettings.current.revision
    ) {
      latestSettings.current = next;
      setSettingsValue(next);
    }
  }, []);
  const [speech, setSpeech] = useState<SpeechState | null>(null);
  const inputInventory = useForegroundRefresh<InputDevice[]>(
    devices,
    String(privacyEpoch),
    !snapshot ||
      ![
        "requesting_permission",
        "loading_model",
        "arming",
        "recording",
        "transcribing",
      ].includes(snapshot.phase),
  );
  const inputs = inputInventory.value ?? [];
  const [input, setInput] = useState("");
  const [literal, setLiteral] = useState(false);
  const [meter, setMeter] = useState<CaptureMeter | null>(null);
  const meterPacket = useRef<{
    sample: CaptureMeter;
    receivedAt: number;
  } | null>(null);
  const getMeter = useCallback(() => meterPacket.current, []);
  const [progress, setProgress] = useState<ModelProgress | null>(null);
  const [modelBusy, setModelBusy] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [draft, setDraft] = useState("");
  const [editing, setEditing] = useState(false);
  const heading = useRef<HTMLHeadingElement>(null);
  const accept = useCallback((next: DictationSnapshot) => {
    if (recoveringPrivacy.current) return;
    if (
      !latest.current ||
      next.event_sequence >= latest.current.event_sequence
    ) {
      // The background poll republishes the same snapshot; keep the object so
      // nothing downstream re-renders or re-runs its effects.
      const kept = keepIfSame(next)(latest.current);
      if (kept === latest.current) return;
      latest.current = kept;
      setSnapshot(kept);
    }
  }, []);
  useEffect(() => {
    let stale = false;
    setPhrase(null);
    if (snapshot?.phase === "ready" && sessionKey) {
      const key = sessionKey;
      void phraseState(key)
        .then((response) => {
          const current = latest.current?.session;
          if (
            !stale &&
            current?.session_id === key.session_id &&
            current.generation === key.generation &&
            current.revision_id === key.revision_id
          ) {
            setPhrase(response.result);
          }
        })
        .catch(() => {
          /* A new session, edit or purge invalidated this read. */
        });
    }
    return () => {
      stale = true;
    };
  }, [sessionKey, snapshot?.phase, privacyEpoch]);
  const refreshModels = useCallback(async () => {
    const next = await modelCommand<SpeechState>({ kind: "status" });
    setSpeech(keepIfSame(next));
    setModelBusy(next.busy);
  }, []);
  const refreshPermissions = useCallback(async () => {
    setPermissions(
      keepIfSame(await invoke<SetupPermissions>("setup_permission_status")),
    );
  }, []);
  const requestSetupPermission = async (
    kind: "microphone" | "accessibility" | "screen_recording",
  ) => {
    setBusy(true);
    setError("");
    try {
      setPermissions(
        await invoke<SetupPermissions>("setup_request_permission", { kind }),
      );
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
      void refreshPermissions().catch(() => {});
    } finally {
      setBusy(false);
    }
  };
  useEffect(() => {
    let disposed = false;
    const releases: (() => void)[] = [];
    const refreshSnapshot = async () => {
      const epoch = latestPrivacyEpoch.current;
      const next = await dictate({ kind: "snapshot" });
      if (!disposed && epoch === latestPrivacyEpoch.current) {
        recoveringPrivacy.current = false;
        accept(next);
      }
    };
    const subscribe = async <T>(name: string, fn: (payload: T) => void) => {
      const stop = await listen<T>(name, ({ payload }) => {
        if (!disposed) fn(payload);
      });
      if (disposed) stop();
      else releases.push(stop);
    };
    void (async () => {
      try {
        await subscribe<DictationSnapshot>("dictation-snapshot-v2", accept);
        await subscribe<SettingsSnapshot>("settings-changed-v1", setSettings);
        await subscribe<ShellStatus>("shell-status-v1", (next) =>
          acceptShell(next),
        );
        await subscribe<OutputView>("insertion-status-v1", acceptOutput);
        await subscribe<null>("library-changed-v1", () => {
          void refreshLibrary();
        });
        await subscribe<null>("privacy-purged-v1", () => {
          recoveringPrivacy.current = true;
          // Forget the identity too: the next native read must repopulate the
          // window even when it equals the snapshot held before the purge.
          latest.current = null;
          setSnapshot(null);
          setDraft("");
          setEditing(false);
          setPhrase(null);
          setOutput(null);
          meterPacket.current = null;
          setMeter(null);
          latestPrivacyEpoch.current += 1;
          setHistoryHidden(true);
          setPrivacyEpoch(latestPrivacyEpoch.current);
          setError("");
          setNotice("");
          void refreshSnapshot().catch(() => {});
        });
        void shellStatus()
          .then((next) => acceptShell(next))
          .catch(() => {});
        const prefs = await settingsCommand({ kind: "get" });
        if (!disposed) {
          setSettings(prefs);
          setInput(prefs.preferences.input_device_id ?? "");
        }
        await subscribe<CaptureMeter>("capture-meter-v2", (p) => {
          if (
            sameOutputSession(latest.current?.session, p.session) &&
            latest.current?.phase === "recording" &&
            (!meterPacket.current ||
              !sameOutputSession(
                meterPacket.current.sample.session,
                p.session,
              ) ||
              p.sequence > meterPacket.current.sample.sequence)
          ) {
            meterPacket.current = { sample: p, receivedAt: performance.now() };
            setMeter((old) =>
              old &&
              sameOutputSession(old.session, p.session) &&
              Math.floor(old.elapsed_ms / 1000) ===
                Math.floor(p.elapsed_ms / 1000) &&
              old.clipping === p.clipping
                ? old
                : p,
            );
          }
        });
        await subscribe<ModelProgress>("model-progress-v1", setProgress);
        await subscribe<{ ok: boolean; message?: string }>(
          "model-result-v1",
          (p) => {
            setModelBusy(false);
            setProgress(null);
            if (!p.ok) setError(p.message ?? "The model operation failed.");
            void refreshModels().catch(() => {});
          },
        );
        await refreshSnapshot();
        await refreshModels();
        await refreshPermissions();
      } catch (e) {
        if (!disposed) setError(e instanceof Error ? e.message : String(e));
      }
    })();
    // Backstop for dropped events. Not run while the window is hidden (closing
    // the window only hides it); showing it again refreshes at once.
    const stopPolling = setVisibleInterval(() => {
      void refreshSnapshot().catch(() => {});
      void refreshModels().catch(() => {});
      void refreshPermissions().catch(() => {});
      void shellStatus()
        .then((p) => {
          if (!disposed) acceptShell(p);
        })
        .catch(() => {});
    }, 1500);
    return () => {
      disposed = true;
      releases.forEach((f) => f());
      stopPolling();
    };
  }, [
    accept,
    acceptOutput,
    refreshModels,
    acceptShell,
    refreshPermissions,
    setSettings,
    refreshLibrary,
  ]);
  // The user flips the switch in System Settings and comes back: re-ask macOS
  // right away instead of waiting for the next poll.
  useEffect(() => {
    const recheck = () => {
      if (document.visibilityState === "hidden") return;
      void refreshPermissions().catch(() => {});
      void shellStatus()
        .then((next) => acceptShell(next))
        .catch(() => {});
    };
    window.addEventListener("focus", recheck);
    document.addEventListener("visibilitychange", recheck);
    return () => {
      window.removeEventListener("focus", recheck);
      document.removeEventListener("visibilitychange", recheck);
    };
  }, [refreshPermissions, acceptShell]);
  useEffect(() => {
    if (permissions?.accessibility) rememberTrusted(window.localStorage);
  }, [permissions?.accessibility]);
  // A dictation was just copied instead of typed: show why, and the fix.
  useEffect(() => {
    if (permissions?.paste_refused) setPage("Setup health");
  }, [permissions?.paste_refused]);
  useEffect(() => {
    if (settings?.persistent) void refreshLibrary();
  }, [settings?.persistent, settings?.revision, refreshLibrary]);
  const editSession = useRef<string | null>(null);
  useEffect(() => {
    const identity =
      snapshot?.phase === "ready"
        ? `${snapshot.session?.session_id}:${snapshot.generation}`
        : null;
    if (identity !== editSession.current || identity === null) {
      setEditing(false);
      setDraft(snapshot?.draft ?? "");
      editSession.current = identity;
    } else if (!editing) setDraft(snapshot?.draft ?? "");
  }, [snapshot, editing]);
  const act = async (command: DictationCommand) => {
    setBusy(true);
    setError("");
    setNotice("");
    try {
      const result = await dictate(command);
      accept(result);
      if (command.kind.startsWith("copy_")) setNotice("Copied to clipboard");
      return result;
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };
  const outputAction = async (command: OutputCommand) => {
    setBusy(true);
    setError("");
    try {
      const result = await outputCommand<OutputView | null>(command);
      if (result?.session) acceptOutput(result);
      if (command.kind === "choose_destination")
        setNotice(
          "Focus your destination field, then choose ‘Use focused field for draft’ in the Jargon menu bar.",
        );
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };
  const insertDraft = async (replace: boolean) => {
    const session = snapshot?.session;
    if (!session || editing) return;
    setBusy(true);
    setError("");
    try {
      const prepared = await outputCommand<{ token: string }>({
        kind: "prepare",
        session,
        replace_selection: replace,
      });
      acceptOutput(
        await outputCommand<OutputView>({
          kind: "commit",
          session,
          token: prepared.token,
        }),
      );
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };
  const savePreferences = async (
    patch: Partial<Preferences>,
    propagateFailure = false,
  ) => {
    if (!settings) {
      if (propagateFailure) throw new Error("Settings are unavailable.");
      return;
    }
    const epoch = latestPrivacyEpoch.current;
    setBusy(true);
    setError("");
    try {
      const next = await settingsCommand({
        kind: "save",
        expected_revision: settings.revision,
        preferences: { ...settings.preferences, ...patch },
      });
      if (epoch !== latestPrivacyEpoch.current) {
        if (propagateFailure) throw new Error("Privacy settings changed.");
        return;
      }
      setSettings(next);
      setInput(next.preferences.input_device_id ?? "");
    } catch (e) {
      if (epoch === latestPrivacyEpoch.current)
        setError(e instanceof Error ? e.message : String(e));
      if (propagateFailure) throw e;
    } finally {
      if (epoch === latestPrivacyEpoch.current) setBusy(false);
    }
  };
  useEffect(() => {
    if (settings) setInput(settings.preferences.input_device_id ?? "");
  }, [settings]);
  const model = async (kind: string, id?: string) => {
    setError("");
    setModelBusy(true);
    try {
      const result = await modelCommand<{ cancelled?: boolean }>({ kind, id });
      if (result.cancelled || kind === "cancel") setModelBusy(false);
      await refreshModels();
    } catch (e) {
      setModelBusy(false);
      setError(e instanceof Error ? e.message : String(e));
    }
  };
  const go = (next: Page) => {
    setPage(next);
    setScrolled(false);
    requestAnimationFrame(() => heading.current?.focus());
  };
  const active =
    !!snapshot &&
    [
      "requesting_permission",
      "loading_model",
      "arming",
      "recording",
      "transcribing",
    ].includes(snapshot.phase);
  const selected = speech?.catalog.find(
    (m) => m.id === speech.status.selectedModelId,
  );
  const installedSelected = speech?.status.models.find(
    (m) => m.id === speech.status.selectedModelId,
  );
  // The headline comes from the native snapshots only; nothing is guessed here.
  const readyState = readiness({
    permissions,
    speechModelReady: speech
      ? !!installedSelected?.installed &&
        !!installedSelected.verified &&
        !installedSelected.error
      : null,
    shell,
    // A key the user chose that macOS did not register: Dictation still works,
    // so this only stops the headline from claiming everything is ready.
    inactiveModes: [
      ...(settings?.preferences.prompt_shortcut &&
      shell &&
      !shell.prompt_shortcut_registered
        ? (["prompt"] as const)
        : []),
      ...(settings?.preferences.contextual_shortcut &&
      shell &&
      !shell.contextual_shortcut_registered
        ? (["command"] as const)
        : []),
    ],
  });
  const pendingModel =
    modelBusy || !!speech?.status.operation || !!snapshot?.retry_available;
  const contextualSession = isContextualSession(
    snapshot?.session,
    shell?.contextual_session,
  );
  const effectivePreferences = effectiveSessionPreferences(
    settings?.preferences ?? null,
    snapshot,
    contextualSession,
  );
  // Typing into the focused app is the product, so a missing Accessibility grant
  // needs attention exactly like a missing microphone.
  const blocked = typingBlocked(permissions);
  const roleInUse = effectiveRole(
    settings?.preferences ?? null,
    profileReply?.resolved ?? null,
  );
  // What Command still needs, from the same snapshots the Command section reads.
  const commandStatus = commandSetup({
    captureOn: settings?.preferences.contextual_capture_enabled ?? false,
    source: settings?.preferences.contextual_source ?? "readable_text",
    context: permissions?.context,
    accessibility: !!permissions?.accessibility,
    screenRecording: !!permissions?.screen_recording,
  });
  // The sidebar dot follows every Setup health row, required or not: it is the
  // same list the page shows, so the dot and the page cannot disagree.
  const needsAttention = healthRows({
    permissions,
    speech,
    shell,
    preferences: settings?.preferences ?? null,
    command: commandStatus,
  }).some((row) => row.status === "attention");
  const openCommandSetup = () => {
    setScreenContextOpen((n) => n + 1);
    go("General");
  };
  const saveDraft = async () => {
    if (snapshot?.session) {
      const result = await act({
        kind: "edit_draft",
        session: snapshot.session,
        text: draft,
      });
      if (
        result?.session?.session_id === latest.current?.session?.session_id &&
        result?.generation === latest.current?.generation &&
        result?.event_sequence === latest.current?.event_sequence
      )
        setEditing(false);
    }
  };
  const startRecording = () => {
    setMeter(null);
    meterPacket.current = null;
    void act({ kind: "start", device_id: input || null, literal });
  };
  return {
    page,
    go,
    heading,
    scrolled,
    setScrolled,
    showSetup,
    setShowSetup,
    screenContextOpen,
    setScreenContextOpen,
    openCommandSetup,
    highlightVision,
    setHighlightVision,
    permissions,
    requestSetupPermission,
    shell,
    settings,
    setSettings,
    savePreferences,
    privacyEpoch,
    latestPrivacyEpoch,
    historyHidden,
    setHistoryHidden,
    library,
    setLibrary,
    libraryError,
    profileReply,
    setProfileReply,
    roleInUse,
    snapshot,
    accept,
    act,
    startRecording,
    output,
    outputAction,
    insertDraft,
    saveDraft,
    phrase,
    speech,
    progress,
    model,
    modelBusy,
    pendingModel,
    selected,
    inputInventory,
    inputs,
    input,
    literal,
    setLiteral,
    meter,
    getMeter,
    busy,
    setBusy,
    error,
    setError,
    notice,
    draft,
    setDraft,
    editing,
    setEditing,
    active,
    readyState,
    effectivePreferences,
    contextualSession,
    blocked,
    needsAttention,
    commandStatus,
  };
}
export type AppState = ReturnType<typeof useAppState>;
