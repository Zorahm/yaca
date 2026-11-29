import { describe, expect, it } from "vitest";

import { DEFAULT_PREFS, onPreferences, setPreferences, type Preferences } from "./client";

describe("preferences subscription in demo mode", () => {
  it("notifies multiple subscribers and keeps remaining subscribers after one unsubscribes", async () => {
    const first: Preferences[] = [];
    const second: Preferences[] = [];

    const offFirst = await onPreferences((prefs) => first.push(prefs));
    const offSecond = await onPreferences((prefs) => second.push(prefs));

    const night: Preferences = { ...DEFAULT_PREFS, theme: "night" };
    await setPreferences(night);

    expect(first).toEqual([night]);
    expect(second).toEqual([night]);

    offSecond();

    const compact: Preferences = { ...night, compact: true };
    await setPreferences(compact);

    expect(first).toEqual([night, compact]);
    expect(second).toEqual([night]);

    offFirst();
    await setPreferences(DEFAULT_PREFS);
  });
});
