import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { zh } from "../src/i18n/strings.zh";
import { en } from "../src/i18n/strings.en";
import { teamMembers } from "../src/session_team_lead";

const leadSource = readFileSync(new URL("../src/session_team_lead.tsx", import.meta.url), "utf8");
const promptSource = readFileSync(new URL("../src/session_system_prompt.tsx", import.meta.url), "utf8");
const mainSource = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8");
const protocolSource = readFileSync(new URL("../src/protocol.ts", import.meta.url), "utf8");

const sessions = [
  { session_id: "s-c", display_name: "Carol", group_id: "team-a", ordinal: 2 },
  { session_id: "s-x", display_name: "Xena", group_id: "team-b", ordinal: 0 },
  { session_id: "s-a", display_name: "Alice", group_id: "team-a", ordinal: 0 },
  { session_id: "s-l", display_name: "Lonely", group_id: null, ordinal: 5 },
  { session_id: "s-b", display_name: "Bob", group_id: "team-a", ordinal: 1 },
];

describe("team lead client contract", () => {
  it("lists a team's members from the Host's membership only, in the Host's order", () => {
    expect(teamMembers(sessions, "team-a").map(({ session_id }) => session_id)).toEqual(["s-a", "s-b", "s-c"]);
    expect(teamMembers(sessions, "team-b").map(({ session_id }) => session_id)).toEqual(["s-x"]);
    // A member who left (group_id changed) is gone from the list at once.
    expect(teamMembers([{ ...sessions[0], group_id: "team-b" }], "team-a")).toEqual([]);
    expect(teamMembers(sessions, "missing-team")).toEqual([]);
  });

  it("submits only an explicit member choice bound to the lead the user saw, never a clear", () => {
    // The command shape: the lead is always a session id; `previous` is the
    // lead the client last read (omitted when none).
    expect(protocolSource).toMatch(/\{ type: "session_group_lead_set"; requester: string; group_id: string; session_id: string; previous\?: string \}/);
    const setCommands = [...leadSource.matchAll(/request\.submit\(\{ type: "session_group_lead_set"[^}]*\}/g)].map(([text]) => text);
    expect(setCommands).toHaveLength(2);
    for (const command of setCommands) {
      expect(command).toContain("session_id: chosen");
      expect(command).toMatch(/previous: (lead|props\.group\.lead_session_id)/);
    }
    // No default: nothing is selected until the user picks a member.
    expect(leadSource).toMatch(/useState<\{ sessionId: string; lead: string \| null \} \| null>\(null\)/);
    // The confirm buttons are disabled until a current member is chosen.
    expect(leadSource).toMatch(/disabled=\{props\.transport\.disabled \|\| request\.busy \|\| !dirty\}/);
    expect(leadSource).toMatch(/disabled=\{props\.transport\.disabled \|\| request\.busy \|\| chosen === null\}/);
    // A draft choice is bound to the lead the user saw when choosing and to
    // the member being current; once invalid it is dropped for good (a member
    // who leaves and rejoins, or a lead that flips back, never resurrects it).
    expect(leadSource).toMatch(/const valid = choice !== null && choice\.lead === lead && memberIds\.has\(choice\.sessionId\);/);
    expect(leadSource).toMatch(/if \(!valid && choice !== null\) setChoice\(null\);/);
    // The confirm carries the lead the user saw (`lead` captured by the draft
    // rule above), never a value read after the choice.
    expect(leadSource).not.toMatch(/previous: props\.group\.lead_session_id/);
    // The mandatory dialog has no way out: no "later", Escape is swallowed;
    // only the ordinary change in the team tab offers Cancel.
    const requiredStart = leadSource.indexOf("export function TeamLeadRequiredDialog");
    const required = leadSource.slice(requiredStart);
    expect(required).not.toMatch(/common\.later/);
    expect(required).not.toMatch(/common\.cancel/);
    expect(required).toMatch(/onCancel=\{event => event\.preventDefault\(\)\}/);
    expect(required).toMatch(/closedby="none"/);
    // The dialog's only close handler reopens it (fail closed); nothing in the
    // required dialog may close or dismiss it on the user's request.
    expect(required).toMatch(/onClose=\{reopenIfClosed\}/);
    expect(required).toMatch(/if \(node && node\.isConnected && !node\.open\) node\.showModal\(\)/);
    expect(required).not.toMatch(/onClose=\{(?:close|props\.onClose|\(\) => [^}]*\.close\(\))/);
    // The Host's `needs_lead` + the legacy marker decide when the mandatory
    // dialog shows: a non-pre-existing gap at once whatever is in focus, a
    // pre-existing one on entry; the client never derives a gap from its view.
    expect(mainSource).toMatch(/group\.needs_lead\s*&& \(!group\.lead_unled_legacy \|\| group\.id === entered\)/);
    expect(leadSource).not.toMatch(/lead_session_id: null|lead_session_id: ""/);
    expect(mainSource).not.toMatch(/dismissedLeadTeam/);
  });

  it("routes the lead result as a private direct reply and keeps the prompt editor immune to it", () => {
    expect(mainSource).toMatch(/event\.type === "session_group_lead_result"/);
    // The prompt editor narrows on the reply shape; a lead result never lands
    // in it (different request ids) and must not touch its text.
    expect(promptSource).toMatch(/else if \("text" in response\) \{/);
  });

  it("marks the lead on the Agent row from the Host's lead field, not from names or order", () => {
    expect(mainSource).toMatch(/sessionGroups\.find\(\(group\) => group\.id === session\.group_id\)\?\.lead_session_id === session\.session_id/);
    expect(mainSource).toMatch(/<button\b(?=[^>]*data-team-lead=)(?=[^>]*aria-description=)/);
    expect(mainSource).not.toContain("session-lead-badge");
    expect(mainSource).toMatch(/data-testid="session-group-needs-lead"/);
  });

  it("ships every lead string in both locales", () => {
    const keys = Object.keys(zh.teamLead).sort();
    expect(keys.length).toBeGreaterThan(0);
    expect(Object.keys(en.teamLead).sort()).toEqual(keys);
    for (const key of keys) {
      expect(zh.teamLead[key as keyof typeof zh.teamLead].trim().length).toBeGreaterThan(0);
      expect(en.teamLead[key as keyof typeof en.teamLead].trim().length).toBeGreaterThan(0);
    }
  });
});
