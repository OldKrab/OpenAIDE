import type { LucideIcon } from "lucide-react";
import type { ReactNode } from "react";
import type { SettingsTabId } from "@openaide/app-shell-contracts";

/** Background a curious user can ask for; never shown until its icon is pressed. */
export type InfoText = { title: string; body: string[] };

export type SettingsTone = "ok" | "warn" | "off" | "busy";

export type SettingsRow = {
  id: string;
  label: string;
  /** One short line that adds a fact the label does not carry. */
  description?: string;
  /** Extra words the search matches; never shown. */
  keywords?: string;
  leading?: ReactNode;
  /** Background for this one setting; section-wide background goes on the group or section. */
  info?: InfoText;
  status?: { tone: SettingsTone; text: string };
  control?: ReactNode;
  /** Full-width content under the label, for settings that are not a single control. */
  below?: ReactNode;
  /** A failure of this row's own action, shown at the row. */
  error?: string;
  selected?: boolean;
  onOpen?: () => void;
  /** Accessible name of `onOpen` when "Open <label>" misreads, as for a row named by an action ("Use another computer"). */
  openLabel?: string;
  /** The row's press waits, such as while a switch is under way; the row dims and keeps its shape. */
  disabled?: boolean;
  /**
   * The row is the action that closes its list, such as "Use another computer", pressed through `onOpen`. It is one
   * accent line without a description or chevron, so it never reads as one of the list's items.
   */
  action?: boolean;
  /** Puts `status` at the start of the description line, for a row whose end holds its actions. */
  statusInline?: boolean;
  /** The row is one of a set to pick from, such as a computer to work on; see `SettingsRowChoice`. */
  choice?: SettingsRowChoice;
  /** Actions on the row's item that are not its main one, behind a ⋯ button at its end. */
  menu?: SettingsRowMenu;
};

/**
 * Pressing the whole row picks it, as a row of the Computers sheet does; there is no separate
 * Use button. The one in use carries a check, the one being picked a ring in its place.
 */
export type SettingsRowChoice = {
  /** Accessible name of the press, such as "Use Studio". */
  label: string;
  state: "available" | "chosen" | "pending";
  onChoose: () => void;
};

export type SettingsRowAction = {
  label: string;
  /** Accessible name when the label needs the item's name, such as "Forget Studio". */
  ariaLabel?: string;
  icon?: ReactNode;
  /** Destroys or removes something: reads red, and comes in the last group. */
  danger?: boolean;
  onSelect: () => void;
};

export type SettingsRowMenu = {
  /** Accessible name of the ⋯ button and its menu, such as "Studio actions". */
  label: string;
  /** Facts about the item that the row leaves out, shown above the actions. */
  details?: string;
  /** Groups of actions, split by lines in the menu. */
  groups: SettingsRowAction[][];
  disabled?: boolean;
};

export type SettingsGroup = {
  id: string;
  title?: string;
  info?: InfoText;
  actions?: ReactNode;
  /** Shown above the rows: a failure or a state that concerns the whole group. */
  notice?: ReactNode;
  /** Shown instead of the card when the group has no rows. */
  empty?: string;
  rows: SettingsRow[];
};

/**
 * One Settings section, declared once. The same declaration renders the page,
 * feeds the search, and places the info affordances, so a setting cannot be
 * visible on the page and missing from search.
 */
export type SettingsSection = {
  id: SettingsTabId;
  label: string;
  icon: LucideIcon;
  /** Current choice worth seeing from the navigation, such as the computer in use. */
  value?: string;
  /**
   * Something waiting for the user here, such as an update. The navigation shows it in place
   * of `value`, in full and in the accent colour, so a phone's section list says where to go.
   */
  attention?: string;
  info?: InfoText;
  action?: ReactNode;
  /** Loading, failure, or empty state for the whole section. */
  notice?: ReactNode;
  groups: SettingsGroup[];
  /** The drilled-in page of one item; replaces the section page while present. */
  detail?: ReactNode;
  /** The drilled-in page shows the section's failure itself, next to the action it belongs to. */
  detailShowsError?: boolean;
  /** Dialogs owned by the section; rendered while the section is on screen. */
  overlay?: ReactNode;
  /** Leaves the drilled-in page. Returns false when the section kept it open to ask first. */
  closeDetail?: () => boolean;
};

export function normalizeNeedle(query: string) {
  return query.trim().toLowerCase();
}

export function infoMatches(info: InfoText | undefined, needle: string) {
  return Boolean(needle && info && infoText(info).includes(needle));
}

/**
 * Keeps the Settings structure and drops what does not match, the way an IDE
 * settings search does. A matching section or group keeps all of its rows.
 */
export function filterSections(sections: SettingsSection[], needle: string): SettingsSection[] {
  if (!needle) return sections;
  return sections.flatMap((section) => {
    if (`${section.label} ${infoText(section.info)}`.toLowerCase().includes(needle)) return [section];
    const groups = section.groups.flatMap((group) => {
      if (groupText(group).includes(needle)) return [group];
      const rows = group.rows.filter((row) => rowText(row).includes(needle));
      return rows.length ? [{ ...group, rows }] : [];
    });
    return groups.length ? [{ ...section, groups }] : [];
  });
}

function infoText(info?: InfoText) {
  return info ? `${info.title} ${info.body.join(" ")}`.toLowerCase() : "";
}

function groupText(group: SettingsGroup) {
  return `${group.title ?? ""} ${infoText(group.info)}`.toLowerCase();
}

function rowText(row: SettingsRow) {
  return `${row.label} ${row.keywords ?? ""} ${row.description ?? ""} ${row.status?.text ?? ""} ${row.menu?.details ?? ""} ${infoText(row.info)}`.toLowerCase();
}
