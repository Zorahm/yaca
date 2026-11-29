import { browser, type BrowserState, type SessionId } from "../../core/client";
import { t } from "../../i18n";

export function BrowserAccess({ session, state, run }: {
  session: SessionId;
  state: BrowserState | null;
  run: (work: Promise<unknown>) => Promise<unknown>;
}) {
  const control = (mode: "pause" | "take" | "resume") => void run(browser.control(session, mode));
  if (!state?.busy && !state?.paused) return null;
  return (
    <div className="browser-agent">
      <div className="browser-agent-label" role="status">
        <span className="browser-agent-dot" />
        <span>{t(state.paused
          ? state.busy ? "browser.pausing" : state.taken ? "browser.you_control" : "browser.paused"
          : "browser.busy")}</span>
      </div>
      {state.paused ? (
        <button type="button" className="btn" onClick={() => control("resume")}>{t("browser.resume")}</button>
      ) : (
        <>
          <button type="button" className="btn" onClick={() => control("pause")}>{t("browser.pause")}</button>
          <button type="button" className="btn" onClick={() => control("take")}>{t("browser.take")}</button>
        </>
      )}
    </div>
  );
}
