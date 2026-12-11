# Hexe — Product Brief

> Draft. Items marked **Open** are not decided yet.

## 1. What Hexe is

Hexe is a complete agentic development environment (ADE) for the desktop. It covers the whole cycle of building software with AI agents: planning the work, doing it with agents, and reviewing the result. The goal is one complete product made of focused modules that share the same projects, tasks and agents, the way JetBrains used to offer a full suite of tools.

**Hexe** is the product. Each module has its own name:

| Module | What it does | Status |
|--------|--------------|--------|
| **Hexe Factory** | The software factory: workers, automations, gates and scorers, configured on the server. A worker is an agent set up in the factory: its role, its model and its instructions. See Open questions. | First goal |
| **Hexe Code** | Work with coding agents on a project: start them, watch them, steer them. | Next |
| **Hexe Boards** | Plan the work: boards, tasks and users, in the style of Jira. Hexe serves the boards itself. | Planned |
| **Hexe Flow** | Automations built on agents, in the style of n8n but made for Hexe. | Planned |
| **Hexe Review** | Code review of your own and your agents' changes, and of other people's code, such as their pull requests. | Planned |

More modules can join later. See [ARCHITECTURE.md](ARCHITECTURE.md) for how modules are built.

Next to the modules, **Hexe CLI** (`hexe`) gives access to every module from a terminal. See section 5.

## 2. Who it is for

Solo developers and small teams.

## 3. How the modules work together

The value of the suite is in the links between the modules:

- **Boards and Code.** A task can say which agent may pick it up. Agents in Hexe Code pick tasks from a board, also automatically.
- **Flow and everything.** A flow starts on a trigger and acts on the other modules. Triggers include pull request events, a schedule and a received email. The full list of triggers and actions is designed when work on Hexe Flow starts. **Open:** a software factory on the server can replace or reshape Hexe Flow. See Open questions.
- **Review and the rest.** Review takes changes from Hexe Code sessions and from other people's pull requests. **Open:** how a review links to its task in Boards.

## 4. Agents

- **First: Claude Code**, through the Claude Agent SDK, so users can work with their Claude subscription. The SDK runs the unmodified Claude Code binary. Hexe does not imitate or replace Claude Code.
- **Next: Codex.**
- Hexe Code is built so that more agents can be added later.

## 5. Hexe CLI

Hexe CLI (`hexe`) is a command-line client for Hexe servers. It is not a module. It is a second client next to the desktop app.

- **Made for agents.** Agents act on Hexe through Hexe CLI instead of an MCP server. A command has fixed arguments, a fixed output and a fixed exit code, so its result is predictable. People can use it too.
- **Covers the modules.** For example, an agent can create, move and assign tasks in Hexe Boards, and leave comments or approve changes in Hexe Review. Every action an agent needs in a module has a command.
- **Servers.** Hexe CLI works with servers the way `gh` works with hosts:
  - `hexe server add <name> <url>` saves a server. The local server is always saved as `local`.
  - `hexe server use <name>` sets the default server. Commands use it when no server is given.
  - `hexe server list` shows the saved servers and the default one.
  - `--server <name>` on any command uses another server for that command only.
- **Output.** Text for people by default. `--json` prints the result as JSON for agents.
- **Open:** whether `hexe` starts a local server when none is running, as the desktop app does.
- **Open:** how Hexe CLI signs in to a remote server. It follows the Boards sign-in.

## 6. Product shape

- **One desktop app and one CLI.** In the app, a narrow rail switches between the modules. Each module has its own sidebar and main pane.
- **Local first.** The app starts a Hexe server on the user's machine when none is running. Hexe Code runs there, next to the user's files and processes.
- **Shared when needed.** A board can live on the local server or on a remote Hexe server shared by a team. The client can connect to several servers at once.
- **Users and access.** The Boards server stores users and handles sign-in and access. Details come later.
- **Platforms.** macOS, Linux and Windows.
- **Built with** Rust and GPUI.
- **License.** Apache-2.0, for now.

## 7. Roadmap

Modules come in this order: **Hexe Factory**, then **Hexe Code**, then **Hexe Boards**. Each module is built server first, then client.

1. **First goal.** Hexe Factory. **Open:** its first milestone and scope.
2. **Next.** Hexe Code: start one Claude Code session on a local project and see its output live, then a simple, usable Hexe Code.
3. **Then.** Hexe Boards.
4. **Later.** Codex support, Hexe Flow and Hexe Review. **Open:** order and scope, and whether Hexe Factory replaces Hexe Flow.
5. **Hexe CLI** grows with the modules. A module ships with the commands agents need to use it.

## 8. Non-goals

- Hexe Boards does not connect to external trackers such as Jira or Linear.

## 9. Open questions

1. **Business model.** Not decided yet. A shared server for teams can support paid subscriptions.
2. **Software factory.** The Hexe server holds the configuration of a software factory: agents, automations, gates that wait for a person, and scorers that grade the results. Every client edits it: the desktop app and Hexe CLI. The server is the center of Hexe, and the clients connect to it. This can replace Hexe Flow or change it into the module that edits and runs the factory. To validate the idea, build one flow end to end: a task in Hexe Boards, a Hexe Code agent implements it, a gate in Hexe Review approves it.
3. **Open Factory Spec.** The [Open Factory Spec](https://www.warp.dev/open-source/open-factory-spec) (OFS) describes a software factory as files in a repository. It is at version 0.1 and Warp maintains it. **Decided:** Hexe has its own factory model. It keeps the ideas of OFS and reuses the solutions OFS has for the hard parts, but it does not follow the OFS format. **Open:** whether Hexe imports or exports OFS files.
4. **Where agents run for a team.** Today Hexe Code runs agents on the user's machine. A factory on a team server needs a place to run agents for the whole team: the server, remote machines or the machines of the team members. Decide this before the team features.
5. **Claude subscriptions on a shared server.** Check the current Anthropic terms for products built on the Claude Agent SDK. They can require API keys instead of a Claude subscription, mainly when one server runs agents for more than one person. The answer can change section 4.
