import { ArrowClockwise, CaretRight, DotsThree, Lock, SpinnerGap, Trash } from "@phosphor-icons/react";
import { DropdownMenu } from "radix-ui";
import { useState } from "react";

import type { ProviderSpec } from "../../core/client";
import type { ProviderPoll } from "../../core/bindings/ProviderPoll";
import { capitalize, t, tp, type Key as TranslationKey } from "../../i18n";
import { PROTOCOL_LABEL_KEY, PROTOCOL_NAME, ProtocolMark, ProviderMark } from "../brand";
import { dateTimeOf } from "../format";
import { isPreset, type KeyState } from "./provider";
import { pollAge, pollErrorLabel, providerAddress, type ProviderStatus } from "./providerStatus";

export const SOURCE_LABEL: Record<KeyState["kind"], TranslationKey> = {
  keychain: "prov.key_source_keychain", environment: "prov.key_source_environment",
  none: "prov.key_source_none", not_needed: "prov.keyless_short",
  loading: "prov.key_checking", unknown: "prov.key_unavailable",
};

export type SubscriptionRowInfo = {
  connected: boolean;
  subtitle: string;
  expired?: boolean;
};

export function ProviderRow({
  spec,
  source,
  poll,
  status,
  pollError,
  now,
  muted,
  compact = muted,
  current,
  locked,
  subscription,
  onOpen,
  onAsk,
  onEdit,
  onDelete,
}: {
  spec: ProviderSpec;
  source: KeyState;
  poll?: ProviderPoll;
  status: ProviderStatus;
  pollError?: string;
  now: number;
  muted: boolean;
  compact?: boolean;
  current: boolean;
  locked: boolean;
  subscription?: SubscriptionRowInfo;
  onOpen: () => void;
  onAsk: () => void;
  onEdit: (focusKey?: boolean) => void;
  onDelete: () => void;
}) {
  const [confirming, setConfirming] = useState(false);
  const [menuOpen, setMenuOpen] = useState(false);
  const address = providerAddress(spec.baseUrl);
  const error = pollError ?? poll?.error ?? undefined;
  const busy = status === "asking" || status === "loading";
  const custom = !isPreset(spec.id);
  const showProtocol = custom || spec.protocol === "decision";
  const tag = custom ? null : address.local ? t("prov.local") : null;
  const protocolChip = showProtocol ? (
    <span className="provider-protocol" title={t(PROTOCOL_LABEL_KEY[spec.protocol])}>
      <ProtocolMark protocol={spec.protocol} size={11} />
      {PROTOCOL_NAME[spec.protocol]}
    </span>
  ) : null;

  const avatar = <span className="provider-avatar" aria-hidden="true">
    <ProviderMark id={spec.id} size={18} fallbackName={spec.displayName} />
  </span>;
  const open = <button type="button" className="provider-open" disabled={locked} onClick={onOpen}
    title={subscription ? subscription.subtitle : spec.baseUrl}
    aria-label={`${subscription ? spec.displayName : `${t("prov.form_models")}: ${spec.displayName}`}`} />;

  // Subscription providers hide API hosts, "not fetched yet", and pre-login refresh controls.
  if (subscription) {
    const showModels = subscription.connected && spec.models.length > 0;
    const subStatus = subscription.expired ? "error" : subscription.connected ? (showModels ? "ready" : status) : "idle";
    return <div className={subscription.connected ? "provider-row" : "provider-row provider-row-setup"} data-status={subStatus} aria-busy={busy}>
      {open}
      {avatar}
      <div className="provider-description">
        <div className="provider-name-line">
          <span className="provider-name">{spec.displayName}</span>
          {current && <span className="provider-current" title={t("prov.current_chat")} aria-label={t("prov.current_chat")} />}
        </div>
        <div className="provider-meta">
          <span className="provider-sub-status">{subscription.subtitle}</span>
        </div>
      </div>
      {subscription.connected ? (
        <>
          <div className="provider-trail">
            <div className="provider-rest">
              {showModels && (
                <span className="provider-status" aria-live="polite" aria-atomic="true">
                  <span className="provider-status-dot" aria-hidden="true" />
                  {tp("prov.models_count", spec.models.length)}
                </span>
              )}
            </div>
            <div className="provider-hover">
              <button type="button" className="btn btn-small"
                disabled={busy || locked} title={t("prov.refresh")}
                aria-label={`${t("prov.refresh")}: ${spec.displayName}`} onClick={onAsk}>
                <ArrowClockwise size={15} aria-hidden="true" />
              </button>
            </div>
          </div>
          <CaretRight size={14} className="provider-chevron" aria-hidden="true" />
        </>
      ) : (
        <button type="button" className="btn btn-small provider-setup" disabled={locked}
          aria-label={`${t("prov.sub_connect")}: ${spec.displayName}`}
          onClick={onOpen}>{t("prov.sub_connect")}</button>
      )}
    </div>;
  }

  // Unconfigured cloud platforms keep the two-line layout so sibling rows match in height.
  if (muted && !compact) {
    return <div className="provider-row provider-row-setup" data-status={status}>
      {open}
      {avatar}
      <div className="provider-description">
        <div className="provider-name-line">
          <span className="provider-name">{spec.displayName}</span>
          {spec.protocol === "decision" && protocolChip}
        </div>
        <div className="provider-meta">
          <span className="provider-host" title={spec.baseUrl}>{address.host}</span>
        </div>
      </div>
      <button type="button" className="btn btn-small provider-setup" disabled={locked}
        aria-label={`${t("prov.edit_row")}: ${spec.displayName}`}
        onClick={() => onEdit(status === "missing_key")}>{t("prov.edit_row")}</button>
    </div>;
  }

  // Providers without a usable key stay one quiet line; the setup button is the only control.
  if (muted) {
    return <div className="provider-row provider-row-muted" data-status={status}>
      {open}
      {avatar}
      <span className="provider-name-line">
        <span className="provider-name">{spec.displayName}</span>
        {spec.protocol === "decision" && protocolChip}
      </span>
      <span className="provider-host" title={spec.baseUrl}>{address.host}</span>
      <button type="button" className="btn btn-small provider-setup" disabled={locked}
        aria-label={`${t("prov.edit_row")}: ${spec.displayName}`}
        onClick={() => onEdit(status === "missing_key")}>{t("prov.edit_row")}</button>
    </div>;
  }

  const statusText = status === "ready" ? tp("prov.models_count", spec.models.length)
    : status === "error" ? pollErrorLabel(error ?? "")
    : status === "empty" ? t("prov.status_empty")
    : status === "asking" ? t("prov.models_asking")
    : status === "loading" ? t("prov.key_checking")
    : capitalize(t("prov.unasked"));
  const retryLabel = status === "unasked" ? t("prov.models_ask") : t("prov.retry");
  const textAction = status === "error" || status === "empty" || status === "unasked";
  const statusTitle = [error, poll ? `${dateTimeOf(poll.checkedAt)} · ${pollAge(poll.checkedAt, now)}` : t("prov.checked_unknown")]
    .filter(Boolean).join("\n");

  return <div className="provider-row" data-status={status} aria-busy={status === "asking"}>
    {open}
    {avatar}
    <div className="provider-description">
      <div className="provider-name-line">
        <span className="provider-name">{spec.displayName}</span>
        {protocolChip}
        {tag && <span className="provider-tag">{tag}</span>}
        {current && <span className="provider-current" title={t("prov.current_chat")} aria-label={t("prov.current_chat")} />}
      </div>
      <div className="provider-meta">
        <span className="provider-host" title={spec.baseUrl}>{address.host}</span>
        {source.kind === "keychain" &&
          <Lock size={11} className="provider-lock" aria-label={t(SOURCE_LABEL.keychain)}>
            <title>{t(SOURCE_LABEL.keychain)}</title>
          </Lock>}
      </div>
    </div>
    <div className="provider-trail">
      <div className="provider-rest">
        <span className="provider-status" aria-live="polite" aria-atomic="true" title={statusTitle}>
          {busy ? <SpinnerGap size={13} className="prov-spin" aria-hidden="true" />
            : <span className="provider-status-dot" aria-hidden="true" />}
          {statusText}
        </span>
        {textAction && <button type="button" className="btn btn-small" tabIndex={-1} aria-hidden="true"
          disabled={busy || locked} onClick={onAsk}>{retryLabel}</button>}
      </div>
      <div className="provider-hover">
        <button type="button" className="btn btn-small"
          disabled={busy || locked} title={textAction ? retryLabel : t("prov.refresh")}
          aria-label={`${textAction ? retryLabel : t("prov.refresh")}: ${spec.displayName}`} onClick={onAsk}>
          {textAction ? retryLabel : <ArrowClockwise size={15} aria-hidden="true" />}
        </button>
      {custom && <DropdownMenu.Root open={menuOpen} onOpenChange={(open) => { setMenuOpen(open); if (!open) setConfirming(false); }}>
        <DropdownMenu.Trigger asChild>
          <button type="button" className="btn btn-row provider-menu-btn" disabled={locked}
            aria-label={`${t("prov.actions")}: ${spec.displayName}`}>
            <DotsThree size={18} weight="bold" />
          </button>
        </DropdownMenu.Trigger>
        <DropdownMenu.Portal>
          <DropdownMenu.Content className="pop provider-menu" align="end" sideOffset={5}
            onEscapeKeyDown={(event) => event.stopPropagation()}>
            {confirming && <div className="provider-delete-note">{t("prov.delete_note", { name: spec.displayName })}</div>}
            <DropdownMenu.Item className="pop-item pop-item-danger" onSelect={(event) => {
              if (confirming) onDelete();
              else { event.preventDefault(); setConfirming(true); }
            }}><Trash size={14} />{t(confirming ? "prov.delete_confirm" : "prov.delete")}</DropdownMenu.Item>
            {confirming && <DropdownMenu.Item className="pop-item" onSelect={() => setMenuOpen(false)}>{t("prov.form_cancel")}</DropdownMenu.Item>}
          </DropdownMenu.Content>
        </DropdownMenu.Portal>
      </DropdownMenu.Root>}
      </div>
    </div>
    <CaretRight size={14} className="provider-chevron" aria-hidden="true" />
  </div>;
}
