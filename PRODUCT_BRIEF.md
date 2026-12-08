# Hexe — Product Brief

> Draft. Items marked **Open** are not decided yet.

## 1. What Hexe is

Hexe is a complete agentic development environment (ADE) for the desktop. It covers the whole cycle of building software with AI agents: planning the work, doing it with agents, and reviewing the result. The goal is one complete product made of focused modules that share the same projects, tasks and agents, the way JetBrains used to offer a full suite of tools.

**Hexe** is the product. Each module has its own name:

| Module | What it does | Status |
|--------|--------------|--------|
| **Hexe Code** | Work with coding agents on a project: start them, watch them, steer them. | First goal |
| **Hexe Boards** | Plan the work: boards, tasks and users, in the style of Jira. Hexe serves the boards itself. | Planned |
| **Hexe Flow** | Automations built on agents, in the style of n8n but made for Hexe. | Planned |
| **Hexe Review** | Code review of your own and your agents' changes, and of other people's code, such as their pull requests. | Planned |

More modules can join later. See [ARCHITECTURE.md](ARCHITECTURE.md) for how modules are built.

## 2. Who it is for

Solo developers and small teams.

## 3. How the modules work together

The value of the suite is in the links between the modules:

- **Boards and Code.** A task can say which agent may pick it up. Agents in Hexe Code pick tasks from a board, also automatically.
- **Flow and everything.** A flow starts on a trigger and acts on the other modules. Triggers include pull request events, a schedule and a received email. The full list of triggers and actions is designed when work on Hexe Flow starts.
- **Review and the rest.** Review takes changes from Hexe Code sessions and from other people's pull requests. **Open:** how a review links to its task in Boards.

## 4. Agents

- **First: Claude Code**, through the Claude Agent SDK, so users can work with their Claude subscription. The SDK runs the unmodified Claude Code binary. Hexe does not imitate or replace Claude Code.
- **Next: Codex.**
- Hexe Code is built so that more agents can be added later.

## 5. Product shape

- **One desktop app.** A narrow rail switches between the modules. Each module has its own sidebar and main pane.
- **Local first.** The app starts a Hexe server on the user's machine when none is running. Hexe Code runs there, next to the user's files and processes.
- **Shared when needed.** A board can live on the local server or on a remote Hexe server shared by a team. The client can connect to several servers at once.
- **Users and access.** The Boards server stores users and handles sign-in and access. Details come later.
- **Platforms.** macOS, Linux and Windows.
- **Built with** Rust and GPUI.
- **License.** Apache-2.0, for now.

## 6. Roadmap

1. **First milestone.** In Hexe Code, start one Claude Code session on a local project and see its output live.
2. **First goal.** A simple, usable Hexe Code. The structure is ready for more modules from the start.
3. **Next.** Codex support, then Hexe Boards, Hexe Flow and Hexe Review. **Open:** order and scope.

## 7. Non-goals

- Hexe Boards does not connect to external trackers such as Jira or Linear.

## 8. Open questions

1. **Business model.** Not decided yet.
