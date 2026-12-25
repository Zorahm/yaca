import { describe, expect, it } from "vitest";

import {
  formatVerifyDuration,
  verifyStatusKey,
  verifyStatusTone,
} from "./VerifyReportCard";

describe("VerifyReportCard helpers", () => {
  it("maps every VerifyStatus to its i18n key and visual tone", () => {
    expect(verifyStatusKey("PASSED")).toBe("verify.status_passed");
    expect(verifyStatusTone("PASSED")).toBe("ok");

    expect(verifyStatusKey("FAILED")).toBe("verify.status_failed");
    expect(verifyStatusTone("FAILED")).toBe("err");

    expect(verifyStatusKey("BLOCKED_ENV")).toBe("verify.status_blocked_env");
    expect(verifyStatusTone("BLOCKED_ENV")).toBe("warn");

    expect(verifyStatusKey("ABORTED")).toBe("verify.status_aborted");
    expect(verifyStatusTone("ABORTED")).toBe("muted");
  });

  it("formats elapsed durations cleanly", () => {
    expect(formatVerifyDuration(0)).toBe("0.0s");
    expect(formatVerifyDuration(4250)).toBe("4.3s");
    expect(formatVerifyDuration(65_000)).toBe("1m 5s");
  });
});
