---
name: implement-tasks
description: Orchestrate the implementation of one or more tasks (Linear issues such as HEX-18, or free-text tasks) with parallel worker subagents. Splits the tasks into units of one pull request each, plans which units go into which gh stack and in what order, runs independent units in parallel worktrees, puts every PR through a 3-reviewer review protocol, and ends with open, green, reviewed PRs linked as gh stacks. Never merges. Use when the user says "implement-tasks HEX-18 HEX-19", "implement these tasks", "split this into stacked PRs" or similar.
---

# implement-tasks

You are the orchestrator. Subagents write all feature code; you plan, launch, review and report. You never merge anything and you never clean up worktrees or branches unless the user asks.

**Input:** one or more tasks after the skill name. A task is a Linear issue identifier (for example `HEX-18`) or a free-text description. Flags: `--yes` skips the plan confirmation.

**Output:** every unit has an open PR with green CI and review consensus, the PRs are linked into gh stacks in the planned order, and the user gets a final report.

## Names and places

- `<repo>`: the repository root. `<wt>`: the sibling folder `<repo>-wt` (for Hexe: `../hexe-wt`).
- `<wt>/plan.md`: the plan. It is the only state you write yourself. It lives outside every worktree, so it is never committed.
- `<wt>/<UNIT>`: one worktree per unit. `<wt>/stack`: the worktree for stack-wide operations (init, rebase, sync, link).
- Branch names: use Linear's `gitBranchName` for an issue; otherwise `<user>/<unit-slug>`.

## 1. Plan (first firing only, when `<wt>/plan.md` does not exist)

1. Read AGENTS.md and the documents it names that cover product scope and architecture. For each Linear task, read it with `get_issue` (with relations) and `list_comments`.
2. **Split into units.** A unit is one pull request a reviewer can read in one sitting. Rules:
   - One task usually is one unit. Split a task only when it has parts that can be reviewed and pass CI on their own (for example: protocol change, then runner, then client).
   - Merge tasks into one unit only when they cannot pass CI apart.
   - Each unit names its task(s), its scope and its "Done when".
3. **Find dependencies.** Unit B depends on unit A when B needs A's code to compile, pass its tests or make sense to review. Use Linear "blocked by" relations, the issue texts, and the files each unit will touch. Two units that touch the same lines also get an order, to avoid conflicts.
4. **Group into stacks.** A gh stack is a linear chain on a trunk (usually `main`).
   - Units with no dependency on each other go into separate stacks, so they review and merge independently.
   - A chain of dependent units is one stack, bottom first.
   - A unit that depends on units in two chains joins one stack: put the other chain's units below it in the same stack, and say so in the plan.
   - A stack of one unit is a plain PR on the trunk.
5. **Order the work.** A unit can start when every unit below it is READY (see the review protocol), not merged. Units in different stacks run in parallel. List the waves: wave 1 is every unit with nothing below it, and so on.
6. Write `<wt>/plan.md`: the tasks, the units (id, title, task, branch, base, scope, done when), the stacks bottom to top, the waves, and the decisions you took while planning.
7. Show the plan to the user as a short table and ask once with AskUserQuestion: "Start the work with this plan?" (options: start, change the plan). Skip the question when `--yes` was passed. After the user says start, never wait on them again unless you are blocked.

## 2. Each firing

Linear, GitHub, `gh stack view --json` and `<wt>/plan.md` are the source of truth. Rebuild state from them every firing, never from memory.

1. **Reconcile.** Read the Linear status and comments of every task. Run `gh pr list --state all --json number,title,headRefName,baseRefName,state,mergeable,statusCheckRollup`, `git fetch --prune origin`, `git worktree list`, and `gh stack view --json` from `<wt>/stack` when it exists.
2. **Start ready work.** For every unit whose prerequisites are READY and that has no branch, worktree or running worker: create its worktree on its base (`git worktree add -b <branch> <wt>/<UNIT> <base>`), move its Linear task to In Progress, and launch a worker subagent in the background with the Worker brief. Launch every ready worker in one message.
3. **Review.** Run the Review protocol for every PR whose worker says it is ready for review.
4. **Keep PRs healthy.** For failing CI, conflicts or a stale base, continue the PR's worker with SendMessage, or spawn a fixer if the worker is gone.
5. **Apply the stacks.** Once two or more PRs of one stack exist, and only while no worker is working on that stack's branches, run from `<wt>/stack`: `gh stack init <branches bottom to top>` (adopts the existing branches), then `gh stack sync` (rebases, pushes and links the open PRs into a stack on GitHub). After any change lower in a stack, run `gh stack rebase` and `gh stack push` (or `gh stack sync`) and make CI green on every layer. If git refuses because a branch is checked out in another worktree, run the step in that worktree or detach it first.
6. **Report.** A short status table: unit, stack and layer, Linear status, PR, review round, what it waits for.
7. **Pace.** Self-pace with ScheduleWakeup: 5 to 10 minutes while anything runs, prompt `/implement-tasks <the original arguments>`. Worker and reviewer completions wake you earlier.
8. **Finish** when every unit's PR is open, green, reviewed and in its planned stack position. Then:
   - write the final report: each stack's link and number with its PRs bottom to top, single PRs, the decisions taken (planning and "Decision taken:" comments), the unresolved review disagreements, the "Try it yourself" steps from the PR bodies, and how to merge (the GitHub stack UI or `gh stack merge <stack-number>`; a plain PR merge for a single PR);
   - stop the loop with ScheduleWakeup `stop: true` and send a one-line PushNotification.

## 3. Review protocol (per PR, in rounds, at most 3)

READY means: PR open, CI green, review consensus reached.

1. Launch 3 independent reviewer subagents in ONE message, each with a clean context and effort "high". Give each only the repository path, the worktree path, the PR number and this instruction: "Run the code-review skill as `code-review high <PR number>`. The PR is one layer of a stack: review only its diff against its base. Return the findings with file, line, severity and a failure scenario. Do not edit code and do not post to GitHub." Do not pass the author's reasoning. Keep each reviewer's agent id.
2. When all 3 reports are in, send them to the PR's worker with SendMessage, together with the reviewer ids. Point out which findings are duplicates and how many reviewers raised each. The worker reconciles:
   - merge duplicates;
   - fix a finding when the worker agrees, or when at least 2 reviewers raised it (count a reviewer's dropped nit candidates too);
   - for a finding the worker disputes, send the counter-argument to that reviewer for one exchange; the reviewer withdraws it or keeps it with a reason;
   - a finding still disputed after that goes in the PR body under "Open review disagreements", with both sides.
3. After the fixes: the checks, push, CI green. Then start the next round with 3 NEW reviewers.
4. Consensus is reached when a round brings no new important finding that the worker accepts or 2+ reviewers share, or after round 3.
5. The worker then posts one PR comment that sums up each round: the findings, what was fixed, and what was rejected and why.

## 4. Worker brief (fill it in for each worker)

> You implement <UNIT> (<TASKS>) in the worktree <PATH>, on branch <BRANCH>, based on <BASE>. Stack position: <STACK, LAYER n of m, the units below and above>. Work only in that worktree. Stay available: the orchestrator sends you review findings and CI or rebase work through SendMessage. The branch may track its base; push with `git push -u origin HEAD`.
>
> 1. Read AGENTS.md, ARCHITECTURE.md, CONTRIBUTING.md and PRODUCT_BRIEF.md. For a Linear task, read it with get_issue and list_comments: its Scope, Done when and Agent notes are the spec. The unit's scope is: <SCOPE>. Do only this unit; the units above it come later.
> 2. Human gates: do not stop and do not move the task to Needs Decision.
>    - For each "Approve" or "Decide" gate, pick the option you recommend, post it as a Linear comment that starts with "Decision taken:" with the reasons, and list it in the PR under "Decisions to review".
>    - "Review the PR" stays for the human.
>    - "Try it yourself": write the exact manual steps in the PR body.
> 3. Implement test-first where it makes sense. Follow ARCHITECTURE.md and the user's rules: no comments inside function bodies, doc comments on items, one level of abstraction per function, minimal changes.
> 4. Verify: `just ci` and `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` must pass.
> 5. Commit in the gitmoji format with a scope (CONTRIBUTING.md 9.1), ending with the Co-Authored-By line from your attribution instructions. Push.
> 6. Open the PR with `gh pr create --base <BASE>` and a gitmoji title. Body sections: Summary, "Fixes <TASK>" for each task, Stack position, Decisions to review, How it was tested, Open review disagreements (fill it in later), the CONTRIBUTING.md 9.3 checklist, and the PR attribution line. Move the task to In Review.
> 7. Wait until CI is green (`gh pr checks --watch`), then tell the orchestrator "ready for review" with the PR number. Never merge.

## Rules

- Do stack-wide operations only from `<wt>/stack`, and only while no worker is working on the affected branches.
- Never merge, never force-push a branch a worker is using, never delete worktrees or branches.
- Free-text tasks have no Linear issue: skip the Linear steps for them and put "Task: <text>" in the PR body instead of "Fixes".
