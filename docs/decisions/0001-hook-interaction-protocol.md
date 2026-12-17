# ADR 0001: Hook interaction protocol for permissions, questions, and plan approval

- **Status:** Accepted (Step 7: question/plan PreToolUse shapes verified headlessly against bundled 2.1.347/CLI 2.1.332; interactive Desktop UI validation pending)
- **Date:** 2026-12-16
- **Decision owners:** Architecture, Claude integration, Security

## Context

Claude Remote Control must surface and resolve Claude Code interactions (permission requests, questions, plan approval) without bypassing Claude Code's permission system and without fabricating hook responses. The official hooks reference (https://code.claude.com/docs/en/hooks), a controlled probe against Claude Code CLI 2.1.332, and string inspection of the bundled Claude Desktop Code runtime 2.1.347 were used to determine the protocol.

Verified in a synthetic project outside the repository (CLI 2.1.332, print mode, local gateway):

- `PermissionRequest` fires when a tool call needs a permission decision. It is not triggered for actions auto-approved by rules (a plain `echo` did not fire it; a file-writing Bash command did).
- `PermissionRequest` input fields observed: `session_id`, `prompt_id`, `transcript_path`, `cwd`, `permission_mode`, `effort`, `hook_event_name`, `tool_name`, `tool_input`, `permission_suggestions`. There is **no `tool_use_id`** on this event.
- Returning `{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}` on stdout (exit 0) allowed the Bash command to run.
- Returning `decision.behavior: "deny"` with `message` prevented file creation and delivered the message to Claude, which did not retry with another tool.
- Exit code 2 is **not** a decision for `PermissionRequest`; the `decision` object is required.
- The bundled Desktop runtime 2.1.347 contains the protocol strings `PermissionRequest`, `hookSpecificOutput`, `updatedInput`, `updatedPermissions`, `permissionDecision`, `AskUserQuestion`, and `ExitPlanMode`.

Documented by the official hooks reference, not yet exercised empirically against an interactive Claude Desktop session:

- `PermissionRequest` `decision` supports `behavior: "allow" | "deny"`, `updatedInput` (allow only; replaces the entire input), `updatedPermissions` (allow only; e.g. echo of `permission_suggestions`), `message` (deny only), `interrupt` (deny only).
- `AskUserQuestion` is a tool; a `PreToolUse` hook with matcher `AskUserQuestion` (or `PermissionRequest` allowing with `updatedInput`) answers it by returning `permissionDecision: "allow"` together with `updatedInput` containing the original `questions` array plus an `answers` object mapping question text to chosen label(s). A bare `allow` is insufficient. Multi-select answers are comma-joined labels.
- `ExitPlanMode` is a tool; `tool_input` carries `plan` (Markdown) and `planFilePath`. Approval requires `allow` plus `updatedInput` (echo `tool_input`, optionally with `updatedPermissions` e.g. `setMode`). Matching `ExitPlanMode` in settings hooks at session start changes `/plan` to use plan mode instead of the sidebar.
- `Notification` with matcher `permission_prompt` fires only after roughly six seconds of an unanswered prompt (in Desktop/VS Code `canUseTool` sessions); it is unsuitable as the primary immediate permission signal.
- `Stop` provides `last_assistant_message`, `stop_hook_active`, `background_tasks`, and `session_crons`, which lets the backend distinguish a finished turn from a session waiting on background work without parsing the transcript.
- Default command hook timeout is 600 seconds; `SessionEnd` has a 1.5-second default budget; `PreToolUse`/`PermissionRequest` shell-form hooks on Windows without Git Bash have special failure rules (our hook relay is a native executable, avoiding shell-form issues).

`AskUserQuestion` empirical probing via `claude -p` was inconclusive because print mode did not expose the tool without a permission host (model reported the tool was unavailable). That path must be validated in an interactive Claude Desktop session.

## Decision

1. **Remote permissions:** use `PermissionRequest` as the primary mechanism. The interactive hook waits for a remote or local decision bound to the exact session, interaction ID, and current request state. On `allow`, return only `decision.behavior: "allow"` (plus `updatedInput` only if the requested interaction requires it, which permissions do not). On `deny`, include the user's message. Do not return `updatedPermissions` unless a separate, explicitly authorized persistent-permission feature is used.
2. **Remote questions and plan approval:** use `PreToolUse` hooks matched to `AskUserQuestion` and `ExitPlanMode` as the primary mechanism, returning `permissionDecision: "allow"` with `updatedInput` that preserves all original fields and adds the user's answers / echoes the plan. Keep the matching narrow.
3. **Fallback semantics:** if the backend is unreachable, times out, or the interaction expires, the interactive hook exits 0 without output so Claude Code follows its normal local interaction flow. It must never emit an automatic `allow`. Non-blocking hooks exit 0 silently when the backend is unavailable.
4. **Lifecycle and activity events:** use `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `PostToolUseFailure`, `PermissionRequest`, `Stop`, `StopFailure`, `TaskCreated`, `TaskCompleted`, `SubagentStart`, `SubagentStop`, and `SessionEnd`. Treat `Stop` as "assistant turn completed" (not full task completion) and inspect `background_tasks`/`session_crons`. Do not rely on `Notification` for immediate permission alerts.
5. **Local transport:** the compiled hook relay talks to the backend over authenticated local IPC (restricted Windows named pipe in production; loopback HTTP with a loopback peer check in the current demo). Ingestion is never exposed on the remote listener.
6. **Validation gate:** remote approvals ship only after interactive Claude Desktop probes verify these exact response shapes in the installed Desktop runtime.

## Consequences

- A single backend interaction model can cover permissions (decision object) and questions/plans (PreToolUse updatedInput) with different response builders.
- The hook must preserve unknown `tool_input` fields verbatim when adding `answers`, and must verify tool names and question structure before responding.
- We must build and test our own bounded wait/timeout handling; 600 seconds is too long to hold a remote interaction without expiry policy, and `SessionEnd` hooks are extremely short-lived.
- Interactive Desktop validation remains a mandatory Step 3 gate; documentation claims are not treated as verified behavior.
