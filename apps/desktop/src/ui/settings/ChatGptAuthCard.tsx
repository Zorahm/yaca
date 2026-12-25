/**
 * ChatGPT subscription (OpenAI "Sign in with ChatGPT" / plan usage) card.
 *
 * Uses the native desktop loopback OAuth flow via `chatgptAuth`. Hidden/disabled
 * outside Tauri (Web / demo stand) where a localhost callback cannot bind.
 */

import { SpinnerGap } from "@phosphor-icons/react";
import { useCallback, useEffect, useRef, useState } from "react";

import { chatgptAuth, type ChatGptAuthStatus, type ChatGptProfile } from "../../core/client";
import { t } from "../../i18n";

function profileLabel(profile: ChatGptProfile): string {
  return profile.email || profile.name || profile.id;
}

export function ChatGptAuthCard({
  onAuthChanged,
  onSignedIn,
}: {
  onAuthChanged?: (status: ChatGptAuthStatus) => void;
  onSignedIn?: (status: ChatGptAuthStatus) => void;
}) {
  const available = chatgptAuth.available();
  const [status, setStatus] = useState<ChatGptAuthStatus | null>(null);
  const [waiting, setWaiting] = useState(false);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [confirmLogoutId, setConfirmLogoutId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [warning, setWarning] = useState<string | null>(null);
  const onAuthChangedRef = useRef(onAuthChanged);
  onAuthChangedRef.current = onAuthChanged;

  const load = useCallback(async () => {
    if (!available) return;
    try {
      const next = await chatgptAuth.status();
      setStatus(next);
      onAuthChangedRef.current?.(next);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }, [available]);

  useEffect(() => {
    void load();
  }, [load]);

  if (!available) {
    return (
      <div className="prov-banner">
        <p className="set-lede">{t("prov.chatgpt_unavailable_web")}</p>
      </div>
    );
  }

  const handleSignIn = async (profileId?: string) => {
    setError(null);
    setWarning(null);
    setWaiting(true);
    try {
      const next = await chatgptAuth.signIn(profileId);
      setStatus(next);
      onAuthChanged?.(next);
      onSignedIn?.(next);
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      if (!/cancel/i.test(message)) {
        setError(message);
      }
    } finally {
      setWaiting(false);
    }
  };

  const handleCancel = async () => {
    try {
      await chatgptAuth.cancelSignIn();
    } finally {
      setWaiting(false);
    }
  };

  const handleSetActive = async (profileId: string) => {
    setError(null);
    setWarning(null);
    setBusyId(profileId);
    try {
      const next = await chatgptAuth.setActiveProfile(profileId);
      setStatus(next);
      onAuthChanged?.(next);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusyId(null);
    }
  };

  const handleLogout = async (profileId: string) => {
    if (confirmLogoutId !== profileId) {
      setConfirmLogoutId(profileId);
      return;
    }
    setConfirmLogoutId(null);
    setError(null);
    setWarning(null);
    setBusyId(profileId);
    try {
      const result = await chatgptAuth.logout(profileId);
      setStatus(result.status);
      if (!result.remoteRevoked) {
        setWarning(t("prov.chatgpt_revoke_warning"));
      }
      onAuthChanged?.(result.status);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusyId(null);
    }
  };

  const profiles = status?.profiles ?? [];
  const activeProfileId = status?.activeProfileId ?? null;
  const activeExpired = profiles.some((p) => p.id === activeProfileId && !p.signedIn);

  return (
    <div className="prov-chatgpt-card" data-testid="chatgpt-auth-card">
      <div className="prov-chatgpt-head">
        <div>
          <h3 className="prov-chatgpt-title">{t("prov.chatgpt_title")}</h3>
          <p className="set-lede">{t("prov.chatgpt_lede")}</p>
        </div>
        {waiting ? (
          <button type="button" className="btn btn-small" onClick={() => void handleCancel()}>
            <SpinnerGap size={13} className="prov-spin" aria-hidden="true" />
            {t("prov.chatgpt_cancel")}
          </button>
        ) : (
          <button
            type="button"
            className="btn btn-small btn-accent"
            disabled={busyId !== null}
            onClick={() => void handleSignIn()}
          >
            {profiles.length > 0 ? t("prov.chatgpt_add_account") : t("prov.chatgpt_sign_in")}
          </button>
        )}
      </div>

      {waiting && (
        <p className="set-lede" role="status">
          {t("prov.chatgpt_waiting")}
        </p>
      )}

      {activeExpired && !error && (
        <div className="set-error" role="alert">
          <span>{t("prov.chatgpt_expired")}</span>{" "}
          <button
            type="button"
            className="btn btn-small"
            disabled={waiting}
            onClick={() => void handleSignIn(activeProfileId ?? undefined)}
          >
            {t("prov.chatgpt_sign_in_again")}
          </button>
        </div>
      )}

      {error !== null && (
        <div className="set-error" role="alert">
          <div>{error}</div>
          {/app limit|usage limit|quota/i.test(error) && (
            <div className="set-lede">{t("prov.chatgpt_app_limit_hint")}</div>
          )}
        </div>
      )}

      {warning !== null && (
        <div className="prov-banner" role="status">
          {warning}
        </div>
      )}

      {status === null && error === null && (
        <p className="set-empty" role="status">
          {t("prov.loading")}
        </p>
      )}

      {profiles.length > 0 && (
        <ul className="prov-chatgpt-profiles">
          {profiles.map((profile) => {
            const isActive = profile.id === activeProfileId;
            const isBusy = busyId === profile.id;
            const confirming = confirmLogoutId === profile.id;
            return (
              <li
                key={profile.id}
                className="prov-chatgpt-profile"
                data-active={isActive ? "true" : "false"}
              >
                <div className="prov-chatgpt-profile-meta">
                  <span className="provider-name">{profileLabel(profile)}</span>
                  <span className="provider-tag">
                    {isActive
                      ? t("prov.chatgpt_active")
                      : profile.signedIn
                        ? t("prov.chatgpt_signed_in")
                        : t("prov.chatgpt_reauth_needed")}
                  </span>
                </div>
                <div className="prov-chatgpt-profile-actions">
                  {!profile.signedIn && (
                    <button
                      type="button"
                      className="btn btn-small"
                      disabled={waiting || isBusy}
                      onClick={() => void handleSignIn(profile.id)}
                    >
                      {t("prov.chatgpt_sign_in_again")}
                    </button>
                  )}
                  {!isActive && profile.signedIn && (
                    <button
                      type="button"
                      className="btn btn-small"
                      disabled={waiting || isBusy}
                      onClick={() => void handleSetActive(profile.id)}
                    >
                      {t("prov.chatgpt_use_profile")}
                    </button>
                  )}
                  <button
                    type="button"
                    className="btn btn-small"
                    disabled={waiting || isBusy}
                    onClick={() => void handleLogout(profile.id)}
                  >
                    {confirming ? t("prov.chatgpt_logout_confirm") : t("prov.chatgpt_logout")}
                  </button>
                </div>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
