/** Providers are grouped by setup, with readiness and the next action on each row. */

import { ArrowClockwise, CaretLeft, Plus } from "@phosphor-icons/react";
import { useCallback, useEffect, useRef, useState } from "react";

import { chatgptAuth, type ChatGptAuthStatus, type ProviderSpec } from "../../core/client";
import { isCloudPlatformProvider, isDecisionProvider, isSubscriptionProvider } from "../../core/provider";
import { t } from "../../i18n";
import { useBackClose } from "../back";
import { PROTOCOL_LABEL_KEY } from "../brand";
import { ChatGptAuthCard } from "./ChatGptAuthCard";
import { ModelCatalog } from "./ModelCatalog";
import { SearchInput, SettingsHeader, SettingsSection } from "./Primitives";
import { ProviderForm } from "./ProviderForm";
import { ProviderRow, SOURCE_LABEL, type SubscriptionRowInfo } from "./ProviderRow";
import { draftFromSpec, emptyDraft, type ProviderDraft } from "./provider";
import { pollErrorHint, pollErrorLabel, providerAddress, providerStatus, STATUS_ORDER } from "./providerStatus";
import { useProviders } from "./useProviders";
import "./providers.css";

type Editing = { draft: ProviderDraft; isNew: boolean; focusKey?: boolean };

function subscriptionRowInfo(status: ChatGptAuthStatus | null): SubscriptionRowInfo {
  const profiles = status?.profiles ?? [];
  const active = profiles.find((p) => p.id === status?.activeProfileId) ?? profiles[0];
  if (!active) {
    return { connected: false, subtitle: t("prov.sub_not_connected") };
  }
  if (!active.signedIn) {
    return { connected: false, expired: true, subtitle: t("prov.sub_reauth_needed") };
  }
  const extra = profiles.length > 1 ? ` · +${profiles.length - 1}` : "";
  const label = active.email || active.name || active.id;
  return { connected: true, subtitle: `${label}${extra}` };
}

export function ProvidersSection({
  onChanged,
  currentProvider,
  onRegisterEscape,
}: {
  onChanged: () => void;
  currentProvider?: string;
  onRegisterEscape?: (fn: (() => boolean) | null) => void;
}) {
  const { providers, error, keySources, pollErrors, reload, save, remove, ask } = useProviders();
  const [openedId, setOpenedId] = useState<string | null>(null);
  const [editing, setEditing] = useState<Editing | null>(null);
  const [search, setSearch] = useState("");
  const [asking, setAsking] = useState<ReadonlySet<string>>(new Set());
  const [chatgptStatus, setChatgptStatus] = useState<ChatGptAuthStatus | null>(null);
  const inFlight = useRef(new Set<string>());
  const [refreshing, setRefreshing] = useState(false);
  const batchRunning = useRef(false);
  const mounted = useRef(true);
  const [now, setNow] = useState(Date.now);

  useEffect(() => {
    mounted.current = true;
    const timer = window.setInterval(() => setNow(Date.now()), 30_000);
    if (chatgptAuth.available()) {
      void chatgptAuth
        .status()
        .then((next) => {
          if (mounted.current) setChatgptStatus(next);
        })
        .catch(() => {});
    }
    return () => {
      mounted.current = false;
      window.clearInterval(timer);
    };
  }, []);

  const askRow = async (spec: ProviderSpec, notify = true) => {
    if (inFlight.current.has(spec.id)) return;
    inFlight.current.add(spec.id);
    setAsking(new Set(inFlight.current));
    try {
      await ask(spec);
    } finally {
      inFlight.current.delete(spec.id);
      if (mounted.current) {
        setAsking(new Set(inFlight.current));
        setNow(Date.now());
      }
      if (notify) onChanged();
    }
  };

  const closeForm = useCallback((preserveError = false) => {
    setEditing(null);
    void reload(preserveError);
    onChanged();
  }, [reload, onChanged]);

  const opened = providers?.list.find((spec) => spec.id === openedId);
  useBackClose(opened !== undefined, () => setOpenedId(null));
  useBackClose(editing !== null, () => closeForm(false));

  useEffect(() => {
    if (!onRegisterEscape) return;
    if (editing !== null) {
      onRegisterEscape(() => {
        closeForm(false);
        return true;
      });
    } else if (opened !== undefined) {
      onRegisterEscape(() => {
        setOpenedId(null);
        return true;
      });
    } else {
      onRegisterEscape(null);
    }
    return () => onRegisterEscape(null);
  }, [editing, opened, closeForm, onRegisterEscape]);

  if (editing !== null) {
    return (
      <>
        <button type="button" className="prov-back" onClick={() => closeForm(false)}>
          <CaretLeft size={13} aria-hidden="true" /> {opened?.displayName ?? t("prov.title")}
        </button>
        <ProviderForm
          key={editing.isNew ? "new" : editing.draft.id}
          draft={editing.draft}
          isNew={editing.isNew}
          focusKey={editing.focusKey}
          taken={providers?.list.map((spec) => spec.id) ?? []}
          onSave={save}
          onSaved={() => closeForm(true)}
          onCancel={() => closeForm(false)}
          checkedAt={providers?.polls[editing.draft.id]?.checkedAt}
        />
      </>
    );
  }

  if (opened) {
    const isSub = isSubscriptionProvider(opened);
    const subInfo = isSub ? subscriptionRowInfo(chatgptStatus) : undefined;
    const subHeaderLede = subInfo?.connected
      ? `${t("prov.sub_header_openai")} · ${subInfo.subtitle}`
      : t("prov.sub_header_openai");
    const apiHeaderLede = [
      t(PROTOCOL_LABEL_KEY[opened.protocol]),
      providerAddress(opened.baseUrl).host,
      t(SOURCE_LABEL[(keySources[opened.id] ?? { kind: "loading" as const }).kind]),
    ].join(" · ");

    return (
      <div className="set-wide">
        <button type="button" className="prov-back" autoFocus onClick={() => setOpenedId(null)}>
          <CaretLeft size={13} aria-hidden="true" /> {t("prov.title")}
        </button>
        <SettingsHeader
          title={opened.displayName}
          lede={isSub ? subHeaderLede : apiHeaderLede}
          actions={
            isSub ? undefined : (
              <button
                type="button"
                className="btn btn-small"
                onClick={() => setEditing({ draft: draftFromSpec(opened), isNew: false })}
              >
                {t("prov.edit_row")}
              </button>
            )
          }
        />
        {error !== null && (
          <div className="set-error" role="alert">
            {error}
          </div>
        )}
        {(() => {
          const raw = pollErrors[opened.id] ?? providers?.polls[opened.id]?.error;
          if (isSub) {
            if (!subInfo?.connected || !raw) return null;
            return (
              <div className="prov-banner" role="alert">
                <div className="prov-banner-title">{pollErrorLabel(raw)}</div>
                <div className="prov-banner-raw">{raw}</div>
              </div>
            );
          }
          const local = providerAddress(opened.baseUrl).local;
          if (raw) {
            const hint = local ? null : pollErrorHint(raw, opened.id);
            return (
              <div className="prov-banner" role="alert">
                <div className="prov-banner-title">{local ? t("prov.local_hint") : pollErrorLabel(raw)}</div>
                {hint !== null && <div className="prov-banner-hint">{hint}</div>}
                <div className="prov-banner-raw">{raw}</div>
              </div>
            );
          }
          return local ? <p className="set-lede">{t("prov.local_hint")}</p> : null;
        })()}
        {isSub && (
          <ChatGptAuthCard
            onAuthChanged={(next) => {
              setChatgptStatus(next);
              void reload();
              onChanged();
            }}
            onSignedIn={(next) => {
              setChatgptStatus(next);
              void askRow(opened);
            }}
          />
        )}
        {(!isSub || subInfo?.connected) && (
          <ModelCatalog
            key={opened.id}
            spec={opened}
            subscription={isSub}
            checkedAt={providers?.polls[opened.id]?.checkedAt}
            onSave={async (spec) => {
              const saved = await save(spec);
              if (saved) onChanged();
              return saved;
            }}
          />
        )}
      </div>
    );
  }

  const sourceOf = (spec: ProviderSpec) => keySources[spec.id] ?? { kind: "loading" as const };
  const statusOf = (spec: ProviderSpec) =>
    providerStatus(spec, sourceOf(spec), providers?.polls[spec.id], asking.has(spec.id), pollErrors[spec.id]);
  const canPoll = (spec: ProviderSpec) =>
    ["keychain", "environment", "not_needed"].includes(sourceOf(spec).kind);
  const listedProviders = (providers?.list ?? []).filter((spec) => !isDecisionProvider(spec));
  const subscriptions = listedProviders.filter(isSubscriptionProvider);
  const cloudPlatforms = listedProviders.filter(isCloudPlatformProvider);
  const apiProviders = listedProviders.filter((spec) => !isSubscriptionProvider(spec) && !isCloudPlatformProvider(spec));
  const pollable = [...cloudPlatforms, ...apiProviders].filter(canPoll);

  const refreshAll = async () => {
    if (batchRunning.current || inFlight.current.size > 0) return;
    batchRunning.current = true;
    setRefreshing(true);
    try {
      for (const spec of pollable) {
        if (!mounted.current) break;
        await askRow(spec, false);
      }
      onChanged();
    } finally {
      batchRunning.current = false;
      if (mounted.current) setRefreshing(false);
    }
  };

  const query = search.trim().toLocaleLowerCase();
  const matchesQuery = (spec: ProviderSpec) =>
    isSubscriptionProvider(spec)
      ? spec.displayName.toLocaleLowerCase().includes(query)
      : `${spec.displayName} ${spec.baseUrl}`.toLocaleLowerCase().includes(query);

  const visibleSubscriptions = subscriptions.filter(matchesQuery);
  const visibleCloudPlatforms = cloudPlatforms.filter(matchesQuery);
  const visible = apiProviders
    .filter(matchesQuery)
    .sort(
      (a, b) =>
        STATUS_ORDER[statusOf(a)] - STATUS_ORDER[statusOf(b)] ||
        a.displayName.localeCompare(b.displayName),
    );
  const groups = [
    { name: t("prov.group_connected"), list: visible.filter(canPoll), muted: false },
    { name: t("prov.group_unconfigured"), list: visible.filter((spec) => !canPoll(spec)), muted: true },
  ];

  return (
    <>
      <SettingsHeader
        title={t("prov.title")}
        lede={t("prov.lede")}
        actions={
          <div className="providers-toolbar">
            <button
              type="button"
              className="btn btn-small"
              disabled={!pollable.length || asking.size > 0 || refreshing}
              onClick={() => void refreshAll()}
            >
              <ArrowClockwise size={14} className={refreshing ? "prov-spin" : undefined} aria-hidden="true" />
              {t("prov.refresh_all")}
            </button>
            <button
              type="button"
              className="btn btn-small btn-accent"
              disabled={refreshing}
              onClick={() => setEditing({ draft: emptyDraft(), isNew: true })}
            >
              <Plus size={14} aria-hidden="true" />
              {t("prov.add")}
            </button>
          </div>
        }
      />

      {error !== null && (
        <div className="set-error" role="alert">
          {error}
        </div>
      )}
      {providers === null && error === null && (
        <p className="set-empty" role="status">
          {t("prov.loading")}
        </p>
      )}
      {providers !== null && (
        <>
          <div className="providers-search-wrap">
            <SearchInput
              value={search}
              onChange={setSearch}
              placeholder={t("prov.search_providers")}
              label={t("prov.search_providers")}
              clearLabel={t("set.clear_search")}
            />
          </div>
          {visibleSubscriptions.length > 0 && (
            <SettingsSection
              title={`${t("prov.group_subscriptions")} · ${visibleSubscriptions.length}`}
            >
              <div className="providers-list">
                {visibleSubscriptions.map((spec) => (
                  <ProviderRow
                    key={spec.id}
                    spec={spec}
                    source={sourceOf(spec)}
                    poll={providers.polls[spec.id]}
                    status={statusOf(spec)}
                    pollError={pollErrors[spec.id]}
                    now={now}
                    muted={false}
                    current={currentProvider === spec.id}
                    locked={refreshing || asking.has(spec.id)}
                    subscription={subscriptionRowInfo(chatgptStatus)}
                    onOpen={() => setOpenedId(spec.id)}
                    onAsk={() => void askRow(spec)}
                    onEdit={(focusKey = false) =>
                      setEditing({ draft: draftFromSpec(spec), isNew: false, focusKey })
                    }
                    onDelete={() =>
                      void remove(spec.id).then((ok) => {
                        if (ok) onChanged();
                      })
                    }
                  />
                ))}
              </div>
            </SettingsSection>
          )}
          {visibleCloudPlatforms.length > 0 && (
            <SettingsSection title={`${t("prov.group_cloud_platforms")} · ${visibleCloudPlatforms.length}`}>
              <div className="providers-list">
                {visibleCloudPlatforms.map((spec) => (
                  <ProviderRow
                    key={spec.id}
                    spec={spec}
                    source={sourceOf(spec)}
                    poll={providers.polls[spec.id]}
                    status={statusOf(spec)}
                    pollError={pollErrors[spec.id]}
                    now={now}
                    muted={!canPoll(spec)}
                    compact={false}
                    current={false}
                    locked={refreshing || asking.has(spec.id)}
                    onOpen={() => setOpenedId(spec.id)}
                    onAsk={() => void askRow(spec)}
                    onEdit={(focusKey = false) =>
                      setEditing({ draft: draftFromSpec(spec), isNew: false, focusKey })
                    }
                    onDelete={() =>
                      void remove(spec.id).then((ok) => {
                        if (ok) onChanged();
                      })
                    }
                  />
                ))}
              </div>
            </SettingsSection>
          )}
          {groups
            .filter((group) => group.list.length > 0)
            .map((group) => (
              <SettingsSection
                key={group.name}
                title={`${group.name} · ${group.list.length}`}
              >
                <div className="providers-list">
                  {group.list.map((spec) => (
                    <ProviderRow
                      key={spec.id}
                      spec={spec}
                      source={sourceOf(spec)}
                      poll={providers.polls[spec.id]}
                      status={statusOf(spec)}
                      pollError={pollErrors[spec.id]}
                      now={now}
                      muted={group.muted}
                      current={currentProvider === spec.id}
                      locked={refreshing || asking.has(spec.id)}
                      onOpen={() => setOpenedId(spec.id)}
                      onAsk={() => void askRow(spec)}
                      onEdit={(focusKey = false) =>
                        setEditing({ draft: draftFromSpec(spec), isNew: false, focusKey })
                      }
                      onDelete={() =>
                        void remove(spec.id).then((ok) => {
                          if (ok) onChanged();
                        })
                      }
                    />
                  ))}
                </div>
              </SettingsSection>
            ))}
          {visible.length === 0 && visibleSubscriptions.length === 0 && visibleCloudPlatforms.length === 0 && (
            <p className="set-empty" role="status">
              {t("prov.search_empty")}
            </p>
          )}
        </>
      )}
    </>
  );
}
