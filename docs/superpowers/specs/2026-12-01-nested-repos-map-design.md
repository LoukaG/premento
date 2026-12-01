# Service maps of workspaces with nested repos

A workspace can be one repo holding many others (submodules or plain clones, e.g. under `repos/`).
A PR on any of them must use the workspace's service map. Today only direct subfolders are scanned,
so the map of such a workspace is linked to the workspace repo alone.

## Finding the repos

The repos of a folder, in this order:

1. The folder itself, when it is a repo.
2. Its submodules, read from `.gitmodules`, cloned or not. Relative URLs are resolved against the
   folder's own remote. Paths leaving the folder are ignored.
3. Repos up to two levels down. Hidden folders, `node_modules` and `target` are skipped, and repos
   found this way are not searched further.

- A submodule is named after its `.gitmodules` URL, which is shared and kept current; its local
  remote may be stale. Other repos are named after their `origin` remote, else their folder.
- Clones of the same remote count once, the first one found. A submodule is known by both its
  `.gitmodules` URL and its local remote.
- Worktrees are looked at last, so one only counts when its repository is not otherwise in the
  folder (e.g. a bare repo with worktrees). Worktrees without a remote are skipped.

## Using the map

- A map saves `repos`: every repo found in its folder. Older maps have none until regenerated.
- A PR uses the first map with a service linked to its repo, else the first map covering its repo.
- With no linked service, the LLM decides from the changed files (the prompt already says so), and
  there is no estimate before the analysis: the PR card shows no "Impacts" line.
- Names are still compared without the owner, ignoring case.

## Prompt

- Each repo is listed with its folder: `owner/name (repos/frontend)`.
- Every service whose code is in a repo must list that repo.
- The 120k character budget is shared: repos needing less than an equal share leave the rest to the
  others, so no repo is cut off for coming last. Files are still cut at 6k characters.
