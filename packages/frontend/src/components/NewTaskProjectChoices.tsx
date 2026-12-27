import { FolderOpen, FolderX } from "lucide-react";
import { Fragment } from "react";
import type { ProjectOption } from "../state/composerOptions";
import { MenuButton } from "./ComposerPrimitives";

const labels = new Intl.Collator(undefined, { sensitivity: "accent" });

/** Keep the collection intact for default selection. Only available Projects take a recent slot. */
export function NewTaskProjectChoices({
  projects,
  recentProjectIds = [],
  selectedId,
  onSelect,
}: {
  projects: ProjectOption[];
  recentProjectIds?: string[];
  selectedId?: string;
  onSelect: (project: ProjectOption) => void;
}) {
  const remaining = new Map(projects.map((project) => [project.projectId, project]));
  const recent: ProjectOption[] = [];
  for (const id of recentProjectIds) {
    const project = remaining.get(id);
    if (!project || project.available === false) continue;
    recent.push(project);
    remaining.delete(id);
    if (recent.length === 3) break;
  }
  const rest = [...remaining.values()].sort((a, b) => labels.compare(a.label, b.label));
  const groups = [
    { heading: "Recent", choices: recent },
    { heading: recent.length ? "Other projects" : "", choices: rest.filter((project) => project.available !== false) },
    { heading: "Unavailable", choices: rest.filter((project) => project.available === false) },
  ];
  return groups.map(({ heading, choices }) => choices.length > 0 && (
    <Fragment key={heading}>
      {heading && <div className="new-task-project-heading">{heading}</div>}
      {choices.map((project) => (
        <MenuButton
          active={selectedId === project.projectId}
          description={project.available === false
            ? `Folder unavailable · ${project.workspaceRoot ?? "Path unavailable"}`
            : project.workspaceRoot}
          icon={project.available === false ? <FolderX size={13} /> : <FolderOpen size={13} />}
          key={project.projectId}
          label={project.label}
          onClick={() => onSelect(project)}
        />
      ))}
    </Fragment>
  ));
}
