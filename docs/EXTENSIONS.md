# Viscosity Extension API v1

An extension is a folder with a `viscosity-extension.json` manifest and any referenced data files.
API v1 loads declarative contributions. It has no extension runtime, JavaScript entry point, file
hooks, or background activation. A future API that can execute extension code will need an
isolation design.

## Install and manage

Put the folder inside a registered workspace, then go to **Settings → Extensions → Install from
Folder**. Enter its workspace-relative or absolute path. Review the contributions and tick each
requested permission before clicking **Install and Enable**. The review lists exact argument vectors,
URLs and prompt templates. Installation copies a validated snapshot under
`<data_dir>/extensions/<id>/`. A changed snapshot has to be reviewed again. Replacing an existing
installation requires confirmation. The enabled switch removes contributions without deleting the
installation.

## Manifest

| Field | Meaning |
| --- | --- |
| `apiVersion` | Required integer `1`. |
| `id` | Required lowercase `publisher.name`. Each part uses letters, digits and hyphens. |
| `name` | Required user-visible name. |
| `version` | Required semantic version, such as `1.0.0`. |
| `description`, `author` | Optional strings displayed at review. |
| `permissions` | Required array of unique values from `process` and `network`. Use an empty array for neither. |
| `contributes` | Required object containing the optional contribution fields below. |

| Contribution | Value and where it appears |
| --- | --- |
| `themes` | Array of [theme documents](THEMES.md) or paths to JSON files. Shown in Themes with the extension name. |
| `voices` | Array of `viscosity-voice/1` objects or paths to JSON files. Each object has `id`, `name` and a `strings` object mapping known UI string IDs to text. Shown in Appearance. |
| `keybindings` | Object mapping command IDs to chord strings such as `Mod+Alt+E`. The review shows conflicts. A user's explicit keybindings take precedence. |
| `workflows` | Array of workflow objects with `id`, `name`, optional `description`, `goalTemplate`, `variables`, `crew`, and `options`. A variable has `name`, `label` and an optional `default`. Shown in Workflows. Duplicate a contributed workflow to edit your own copy. |
| `environmentTemplates` | Array of profile templates with `id`, `name`, optional `shellId`, workspace-relative `cwd`, `env`, `preferredAgent`, and `tasks`. Each task has `id`, `label`, `argv` and optional `cwd` and `kind`. Shown among the Environments starter templates. |
| `acpAgents` | Array of objects with `id`, `name`, `command` and `args`. Requires `process`. Uses the app's existing ACP integration. |
| `commands` | Array of command objects with `id`, `title`, `category`, and `run`. The palette adds the extension name to the category. Use the extension's ID as the command namespace to avoid conflicts. |

A workflow's `crew` has a `planner`, one to four `implementers`, and a `reviewer` that may be
null. Roles have `adapterId`, `permissionMode`, and nullable `model` and `instructions`.
The `options` object has `maxParallel`, `approvePlan`, `approveMerges`, `maxReviewRounds`,
and nullable `validation`. Validation has `argv` and `timeoutSecs`.

| Command `run.type` | Fields and permission |
| --- | --- |
| `task` | `argv` at the workspace root, displayed in Tasks output. Requires `process`. |
| `openUrl` | `url` must use HTTPS and contain no credentials. Requires `network`. |
| `agentPrompt` | `template` may use `{{selection}}` and `{{file}}`. The composer shows the result for review. Sending remains a separate user action. |

## Boundaries

Installing data has no startup action. A process permission lets the extension expose commands or
ACP agents that use the host account's permissions when invoked. A network permission lets an
explicit command open an HTTPS URL. Saved workflows and templates use the app's regular mission
and task controls when the user chooses to use them. This is an approval model for app actions,
with no process sandbox.

Limits are 2 MiB and 200 files per extension and 64 KiB per contributed theme or voice. Paths must
stay within the folder. Absolute paths, traversal and escaping symlinks are rejected. Unknown
manifest keys and contribution kinds are rejected, as are built-in ID collisions. A change to
installed files invalidates the reviewed snapshot.

The [working template](../extensions/template/) includes a theme, a voice, a keybinding, a workflow,
and two commands. Its task prints the installed Node version and requests `process`.
