/**
 * Draft state and command calls behind `ProviderForm` and `ModelCatalog`.
 */

import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import {
  apiKeySource,
  discoverModels,
  forgetApiKey,
  providers as registry,
  setApiKey,
  type Asked,
  type ModelInfo,
  type ProviderSpec,
} from "../../core/client";
import {
  draftProblems,
  draftToSpec,
  mergeAnswer,
  needsKey,
  type HeaderDraft,
  type KeyState,
  type ProviderDraft,
} from "./provider";
import { isCloudPlatformProvider } from "../../core/provider";

const SETTLE_MS = 700;

function reachOf(draft: ProviderDraft): string {
  return JSON.stringify([
    draft.protocol,
    draft.baseUrl.trim(),
    draft.headers.map((header) => [header.name.trim(), header.value]),
  ]);
}

function modelsIn(asked: Asked, id: string): Array<ModelInfo> | null {
  return asked.providers.list.find((p) => p.id === id)?.models ?? null;
}

export function useProviderForm({
  draft: initial,
  isNew,
  taken,
  onSave,
  onSaved,
  checkedAt,
  autoAsk = true,
}: {
  draft: ProviderDraft;
  isNew: boolean;
  taken: ReadonlyArray<string>;
  onSave: (spec: ProviderSpec) => Promise<boolean>;
  onSaved: () => void;
  checkedAt?: number;
  /** Disable background `discoverModels` polling inside the edit form so it
      never autosaves or mutates models until the user submits. */
  autoAsk?: boolean;
}) {
  const [draft, setDraft] = useState<ProviderDraft>(initial);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [modelsSaveState, setModelsSaveState] = useState<"idle" | "saving" | "saved" | "error">("idle");
  const pendingModels = useRef<ModelInfo[] | null>(null);
  const rollbackModels = useRef<ModelInfo[] | null>(null);
  const savingModels = useRef<Promise<void> | null>(null);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const latest = useRef(draft);
  latest.current = draft;

  function flushModels(): Promise<void> {
    if (savingModels.current) return savingModels.current;
    const run = async () => {
      while (pendingModels.current !== null) {
        const models = pendingModels.current;
        pendingModels.current = null;
        if (mounted.current) setModelsSaveState("saving");
        const spec = draftToSpec({ ...initial, models }, taken);
        if (spec === null || !(await onSave(spec))) {
          pendingModels.current = null;
          if (mounted.current) {
            if (rollbackModels.current !== null) {
              const prev = rollbackModels.current;
              setDraft((now) => ({ ...now, models: prev }));
            }
            setModelsSaveState("error");
          }
          rollbackModels.current = null;
          return;
        }
        rollbackModels.current = models;
      }
      rollbackModels.current = null;
      if (mounted.current) setModelsSaveState("saved");
    };
    savingModels.current = run().finally(() => {
      savingModels.current = null;
    });
    return savingModels.current;
  }

  function changeModels(models: ModelInfo[]) {
    if (rollbackModels.current === null) {
      rollbackModels.current = latest.current.models;
    }
    setDraft((now) => ({ ...now, models }));
    if (isNew || reachOf(latest.current) !== openedWith.current) {
      setModelsSaveState("idle");
      return;
    }
    pendingModels.current = models;
    void flushModels();
  }
  const changeModelsRef = useRef(changeModels);
  changeModelsRef.current = changeModels;

  // --- models --------------------------------------------------------------

  const [modelsBusy, setModelsBusy] = useState(false);
  const [pickingCurrent, setPickingCurrent] = useState(false);
  const [modelsError, setModelsError] = useState<string | null>(null);
  const [modelsAnswered, setModelsAnswered] = useState(checkedAt !== undefined);
  const [modelsCheckedAt, setModelsCheckedAt] = useState(checkedAt);
  const asked = useRef(0);
  const openedWith = useRef(reachOf(initial));
  const askedFor = useRef(openedWith.current);

  const ask = useCallback(async (current: ProviderDraft) => {
    if (!current.id.trim() || !current.baseUrl.trim()) return;
    const question = ++asked.current;
    askedFor.current = reachOf(current);
    setModelsBusy(true);
    setModelsError(null);
    setModelsAnswered(false);
    try {
      const models = await discoverModels({
        id: current.id.trim(),
        displayName: current.displayName.trim() || current.id.trim(),
        protocol: current.protocol,
        baseUrl: current.baseUrl.trim(),
        headers: Object.fromEntries(
          current.headers
            .map((header) => [header.name.trim(), header.value])
            .filter(([name]) => name !== ""),
        ),
        models: current.models,
      });
      if (!mounted.current || question !== asked.current) return;
      changeModelsRef.current(mergeAnswer(latest.current.models, models));
      setModelsAnswered(true);
      setModelsCheckedAt(Date.now());
    } catch (e) {
      if (!mounted.current || question !== asked.current) return;
      setModelsError(String(e));
    } finally {
      if (mounted.current && question === asked.current) setModelsBusy(false);
    }
  }, []);

  const askForModels = useCallback(() => void ask(latest.current), [ask]);

  const pickCurrentModels = useCallback(async () => {
    const id = latest.current.id.trim();
    if (!id || pickingCurrent) return;
    setPickingCurrent(true);
    setModelsError(null);
    try {
      await savingModels.current;
      const updated = await registry.pickCurrent(id);
      if (!mounted.current) return;
      const next = updated.list.find((p) => p.id === id)?.models;
      if (next) {
        setDraft((now) => ({ ...now, models: next }));
        setModelsSaveState("saved");
      }
    } catch (e) {
      if (mounted.current) setModelsError(String(e));
    } finally {
      if (mounted.current) setPickingCurrent(false);
    }
  }, [pickingCurrent]);

  const reach = reachOf(draft);
  useEffect(() => {
    if (!autoAsk || isNew || reach === askedFor.current) return;
    const timer = setTimeout(() => void ask(latest.current), SETTLE_MS);
    return () => clearTimeout(timer);
  }, [autoAsk, isNew, reach, ask]);

  // --- key section ---------------------------------------------------------

  const [keyValue, setKeyValue] = useState("");
  const [keyBusy, setKeyBusy] = useState(false);
  const [keyError, setKeyError] = useState<string | null>(null);
  const [askedSource, setAskedSource] = useState<KeyState>({
    kind: isNew ? "unknown" : "loading",
  });
  const [sourceSeq, setSourceSeq] = useState(0);

  useEffect(() => {
    if (isNew) return;
    let live = true;
    apiKeySource(initial.id).then(
      (source) => {
        if (live) setAskedSource({ kind: source });
      },
      () => {
        if (live) setAskedSource({ kind: "unknown" });
      },
    );
    return () => {
      live = false;
    };
  }, [isNew, initial.id, sourceSeq]);

  const reloadSource = useCallback(() => {
    setSourceSeq((n) => n + 1);
  }, []);

  const keyState: KeyState = needsKey(draft.protocol, draft.headers)
    ? askedSource
    : { kind: "not_needed" };

  async function saveKey() {
    const value = keyValue.trim();
    const id = latest.current.id.trim();
    if (!value || !id || keyBusy) return;
    setKeyBusy(true);
    setKeyError(null);
    setModelsError(null);
    try {
      await savingModels.current;
      const answer = await setApiKey(value, id);
      if (!mounted.current) return;
      setKeyValue("");
      reloadSource();
      const current = latest.current;
      if (reachOf(current) !== openedWith.current) {
        if (autoAsk) void ask(current);
        return;
      }
      asked.current += 1;
      askedFor.current = openedWith.current;
      setModelsBusy(false);
      const models = modelsIn(answer, id);
      if (answer.pollError !== null) {
        setModelsError(answer.pollError);
        setModelsAnswered(false);
      } else if (models !== null) {
        setDraft((now) => ({ ...now, models: mergeAnswer(now.models, models) }));
        setModelsError(null);
        setModelsAnswered(true);
        setModelsCheckedAt(Date.now());
      }
    } catch (e) {
      if (mounted.current) setKeyError(String(e));
    } finally {
      if (mounted.current) setKeyBusy(false);
    }
  }

  async function forgetKey() {
    const current = latest.current;
    const id = current.id.trim();
    if (keyState.kind !== "keychain" || keyBusy) return;
    setKeyBusy(true);
    setKeyError(null);
    try {
      await forgetApiKey(id);
      if (!mounted.current) return;
      reloadSource();
      if (autoAsk) void ask(latest.current);
    } catch (e) {
      if (mounted.current) setKeyError(String(e));
    } finally {
      if (mounted.current) setKeyBusy(false);
    }
  }

  // --- draft fields ----------------------------------------------------------

  const problems = useMemo(() => draftProblems(draft), [draft]);

  const patch = useCallback((next: Partial<ProviderDraft>) => {
    setDraft((now) => ({ ...now, ...next }));
  }, []);

  const patchHeader = useCallback((index: number, next: Partial<HeaderDraft>) => {
    setDraft((now) => ({
      ...now,
      headers: now.headers.map((header, at) =>
        at === index ? { ...header, ...next } : header,
      ),
    }));
  }, []);

  const addHeader = useCallback(() => {
    setDraft((now) => ({
      ...now,
      headers: [...now.headers, { name: "", value: "" }],
    }));
  }, []);

  const removeHeader = useCallback((index: number) => {
    setDraft((now) => ({
      ...now,
      headers: now.headers.filter((_, at) => at !== index),
    }));
  }, []);

  // --- submit ----------------------------------------------------------------

  async function submit() {
    const current = latest.current;
    let spec = draftToSpec(current, taken);
    if (spec === null || busy) return;
    setBusy(true);
    setError(null);
    try {
      await savingModels.current;
      const key = keyValue.trim();
      const cloudReachChanged =
        !isNew && isCloudPlatformProvider(spec) && reachOf(current) !== openedWith.current;
      if (cloudReachChanged) {
        if (!(await onSave(spec))) return;
        if (key) {
          await setApiKey(key, spec.id);
          if (!mounted.current) return;
          setKeyValue("");
        }
        if (mounted.current) onSaved();
        return;
      }
      if (key) {
        const answer = await setApiKey(key, spec.id);
        if (!mounted.current) return;
        setKeyValue("");
        const models = modelsIn(answer, spec.id);
        if (reachOf(current) === openedWith.current && answer.pollError === null && models !== null) {
          spec = { ...spec, models: mergeAnswer(spec.models, models) };
        }
      }
      if (await onSave(spec)) {
        if (mounted.current) onSaved();
      }
    } catch (e) {
      if (mounted.current) setError(String(e));
    } finally {
      if (mounted.current) setBusy(false);
    }
  }

  return {
    draft,
    patch,
    patchHeader,
    addHeader,
    removeHeader,
    askForModels,
    pickCurrentModels,
    pickingCurrent,
    modelsBusy,
    modelsError,
    modelsAnswered,
    modelsCheckedAt,
    changeModels,
    modelsSaveState,
    problems,
    busy,
    error,
    submit,
    keyValue,
    setKeyValue,
    keyState,
    keyBusy,
    keyError,
    saveKey,
    forgetKey,
  };
}
