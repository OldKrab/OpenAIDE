import { type InputHTMLAttributes, type KeyboardEvent, useContext, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { Check, ChevronDown, CircleX, LoaderCircle, MessageCircleQuestion } from "lucide-react";
import type { ElicitationField, ElicitationMessage, ElicitationResponse, ElicitationValue } from "@openaide/app-shell-contracts";
import { RequestWait } from "./timeMarks";
import { initialQuestionValues, submittedQuestionValues, validateQuestionValues, type QuestionValues } from "./questionFormModel";
import type { QuestionResponseState } from "./QuestionCard";
import { markAnswered, settled } from "./answerGuard";
import { foldQuestionCard } from "./questionFold";
import { ChatContentSizeChangeContext, ChatPauseFollowingContext } from "./ChatActivityView";
import { slide } from "./heightSlide";

type StringField = Extract<ElicitationField, { kind: "string" }>;
type Group = { field: ElicitationField; other?: StringField };

/**
 * A pending Question on the phone: the question as the title, each answer a full-width row,
 * and Submit as the one filled button. Validation and the response are today's; only the layout is new.
 */
export function PhoneQuestion({ elicitation, onRespond, response }: {
  elicitation: ElicitationMessage;
  onRespond: (requestId: string, response: ElicitationResponse) => void;
  response?: QuestionResponseState;
}) {
  const [values, setValues] = useState<QuestionValues>(() => initialQuestionValues(elicitation.fields));
  const [errors, setErrors] = useState<Record<string, string>>({});
  const form = useRef<HTMLFormElement>(null);
  const shownAt = useRef(performance.now());
  useEffect(() => { shownAt.current = performance.now(); }, [elicitation.request_id]);
  const responding = response?.responding ?? false;
  // The answered form leaves by folding into its record; one that only scrolls out of the list does not.
  const answered = useRef(false);
  useEffect(() => { if (response?.error) answered.current = false; }, [response?.error]);
  useLayoutEffect(() => () => { if (answered.current && form.current) foldQuestionCard(form.current); }, []);
  const requestId = elicitation.app_server_request_id ?? elicitation.request_id;
  const groups = groupFields(elicitation.fields);
  const change = (fieldId: string, value: ElicitationValue | undefined) => {
    setValues((current) => ({ ...current, [fieldId]: value }));
    setErrors((current) => {
      if (!current[fieldId]) return current;
      const next = { ...current };
      delete next[fieldId];
      return next;
    });
  };
  // With several questions each one is its own heading, and the shared prompt (Claude's is boilerplate) steps back.
  const several = asksEach(groups);
  const submit = () => {
    if (!settled(shownAt.current)) return;
    const nextErrors = validateQuestionValues(elicitation.fields, values);
    setErrors(nextErrors);
    const first = elicitation.fields.find((field) => nextErrors[field.id]);
    if (first) {
      // The first field to fix gets focus, so a screen reader and the eye land on the same thing.
      form.current?.querySelector<HTMLElement>(`[data-input="${CSS.escape(first.id)}"]`)?.focus();
      return;
    }
    markAnswered();
    answered.current = true;
    onRespond(requestId, { action: "submit", content: submittedQuestionValues(values) });
  };
  return (
    <form
      aria-labelledby={`${requestId}-title`}
      className="question-card q-ask"
      noValidate
      onSubmit={(event) => { event.preventDefault(); submit(); }}
      ref={form}
    >
      <header className="q-ask-head">
        <MessageCircleQuestion aria-hidden="true" size={16} />
        <span aria-atomic="true" aria-live="polite" className="q-ask-kind" role="status">{responding ? "Sending answer" : "Question"}</span>
        {responding ? null : <RequestWait since={elicitation.requested_at} />}
      </header>
      <h3 className="q-ask-title" data-quiet={several || undefined} id={`${requestId}-title`}>{elicitation.prompt}</h3>
      <div className="q-ask-fields">
        {groups.map(({ field, other }) => (
          <Field
            asks={several && Boolean(field.description)}
            disabled={responding}
            errors={errors}
            field={field}
            key={field.id}
            marked={elicitation.fields.some((item) => item.required) && elicitation.fields.some((item) => !item.required)}
            onChange={change}
            other={other}
            values={values}
          />
        ))}
      </div>
      {response?.error ? <p className="q-ask-error" role="alert">{response.error}</p> : null}
      <div className="q-ask-answers">
        <button className="q-ask-quiet" disabled={responding} onClick={() => { if (!settled(shownAt.current)) return; markAnswered(); answered.current = true; onRespond(requestId, { action: "cancel" }); }} type="button">Cancel</button>
        <button className="q-ask-primary" data-sending={responding || undefined} disabled={responding} type="submit">
          <span>Submit</span>
          {responding ? <LoaderCircle aria-hidden="true" size={16} /> : null}
        </button>
      </div>
    </form>
  );
}

/**
 * Claude sends each question as a choice followed by an optional text field titled "Other".
 * That text belongs to the choice, so it is drawn as its last row, not as a field of its own.
 */
function groupFields(fields: ElicitationField[]): Group[] {
  const groups: Group[] = [];
  for (const field of fields) {
    const last = groups.at(-1);
    const isOther = field.kind === "string" && field.format !== "multiline" && field.label.trim().toLowerCase() === "other";
    if (isOther && last && !last.other && (last.field.kind === "singleSelect" || last.field.kind === "multiSelect")) {
      last.other = field as Extract<ElicitationField, { kind: "string" }>;
      continue;
    }
    groups.push({ field });
  }
  return groups;
}

/**
 * A form asks one question per field when every field carries its own wording, as Claude's several questions do.
 * A form where only some fields have a description is one question with hints, like "Leave empty for no limit".
 */
function asksEach(groups: Group[]) {
  return groups.length > 1 && groups.every((group) => group.field.description?.trim());
}

function Field({ asks, disabled, errors, field, marked, onChange, other, values }: {
  asks: boolean;
  disabled: boolean;
  errors: Record<string, string>;
  field: ElicitationField;
  /** Only a form that mixes required and optional fields says which is which. */
  marked: boolean;
  onChange: (fieldId: string, value: ElicitationValue | undefined) => void;
  other?: StringField;
  values: QuestionValues;
}) {
  const id = useId();
  const value = values[field.id];
  const error = errors[field.id];
  const otherError = other ? errors[other.id] : undefined;
  const limits = field.kind === "multiSelect" ? pickLimits(field.min_items, field.max_items) : undefined;
  const hint = [field.description && !asks ? field.description : "", limits ?? ""].filter(Boolean).join(". ");
  const head = (
    <span className="q-ask-label">
      {asks ? <small>{field.label}</small> : <strong>{field.label}{marked && !field.required ? <span className="q-ask-optional"> · optional</span> : null}</strong>}
      {asks ? <strong id={`${id}-d`}>{field.description}</strong> : hint ? <small id={`${id}-d`}>{hint}</small> : null}
    </span>
  );
  const errorLine = (text: string | undefined, key: string) => text ? <p className="q-ask-field-error" id={`${id}-${key}`} role="alert">{text}</p> : null;
  const described = [asks || hint ? `${id}-d` : "", error ? `${id}-e` : ""].filter(Boolean).join(" ") || undefined;
  const otherInput = other ? (
    <OtherInput
      describedBy={otherError ? `${id}-oe` : undefined}
      disabled={disabled}
      field={other}
      invalid={Boolean(otherError)}
      onChange={(text) => {
        onChange(other.id, text || undefined);
        // A written answer replaces a single pick, and a pick replaces the text: one question, one answer.
        if (text && field.kind === "singleSelect" && value !== undefined) onChange(field.id, undefined);
      }}
      value={values[other.id]}
    />
  ) : null;

  if (field.kind === "singleSelect" || field.kind === "multiSelect" || field.kind === "boolean") {
    const options = field.kind === "boolean"
      ? [{ value: "true", label: "Yes" }, { value: "false", label: "No" }]
      : field.options.map((option) => ({ value: option.value, label: option.label, description: option.description }));
    const multi = field.kind === "multiSelect";
    const picked = (option: string) => field.kind === "boolean" ? String(value) === option : multi ? Array.isArray(value) && value.includes(option) : value === option;
    const pick = (option: string, on: boolean) => {
      if (field.kind === "boolean") onChange(field.id, option === "true");
      else if (multi) {
        const current = Array.isArray(value) ? value : [];
        onChange(field.id, on ? [...current, option] : current.filter((item) => item !== option));
      } else {
        onChange(field.id, option);
        if (other) onChange(other.id, undefined);
      }
    };
    if (field.kind === "singleSelect" && options.length > 5) {
      return (
        <div className="q-ask-field" data-invalid={Boolean(error) || undefined}>
          <label className="q-ask-label-for" htmlFor={`${id}-s`}>{head}</label>
          <span className="q-ask-select">
            <select aria-describedby={described} aria-invalid={Boolean(error)} data-input={field.id} disabled={disabled} id={`${id}-s`} onChange={(event) => { const next = event.currentTarget.value; if (next) pick(next, true); else onChange(field.id, undefined); }} value={typeof value === "string" ? value : ""}>
              <option value="">Choose…</option>
              {options.map((option) => <option key={option.value} value={option.value}>{option.label}</option>)}
            </select>
            <ChevronDown aria-hidden="true" size={16} />
          </span>
          {errorLine(error, "e")}
          {otherInput}
          {errorLine(otherError, "oe")}
        </div>
      );
    }
    return (
      <fieldset className="q-ask-field" data-invalid={Boolean(error) || undefined} disabled={disabled}>
        <legend>{head}</legend>
        <div className="q-ask-options" data-pair={field.kind === "boolean" || undefined}>
          {options.map((option, index) => (
            <label className="q-ask-option" key={option.value}>
              <input
                aria-describedby={described}
                aria-invalid={Boolean(error) || undefined}
                checked={picked(option.value)}
                data-input={index === 0 ? field.id : undefined}
                name={`${id}-o`}
                onChange={(event) => pick(option.value, event.currentTarget.checked)}
                type={multi ? "checkbox" : "radio"}
              />
              <span aria-hidden="true" className="q-ask-mark" data-shape={multi ? "box" : "dot"}>{multi ? <Check size={14} strokeWidth={3} /> : null}</span>
              <span className="q-ask-option-text">
                <span>{option.label}</span>
                {"description" in option && option.description ? <small>{option.description}</small> : null}
              </span>
            </label>
          ))}
          {otherInput}
        </div>
        {errorLine(error, "e")}
        {errorLine(otherError, "oe")}
      </fieldset>
    );
  }

  const common = {
    "aria-describedby": described,
    "aria-invalid": Boolean(error),
    "data-input": field.id,
    disabled,
    id: `${id}-i`,
  };
  return (
    <div className="q-ask-field" data-invalid={Boolean(error) || undefined}>
      <label className="q-ask-label-for" htmlFor={`${id}-i`}>{head}</label>
      {field.kind === "string" && field.format === "multiline" ? (
        <textarea
          {...common}
          className="q-ask-input"
          maxLength={field.max_length}
          onChange={(event) => onChange(field.id, event.currentTarget.value)}
          rows={3}
          value={typeof value === "string" ? value : ""}
        />
      ) : field.kind === "string" ? (
        <TextInput {...common} field={field} onChange={(text) => onChange(field.id, text)} value={value} />
      ) : (
        <NumberInput {...common} field={field} onChange={(next) => onChange(field.id, next)} value={value} />
      )}
      {errorLine(error, "e")}
    </div>
  );
}

function OtherInput({ describedBy, disabled, field, invalid, onChange, value }: {
  describedBy?: string;
  disabled: boolean;
  field: StringField;
  invalid: boolean;
  onChange: (text: string) => void;
  value: ElicitationValue | undefined;
}) {
  return (
    <TextInput
      aria-describedby={describedBy}
      aria-invalid={invalid || undefined}
      aria-label={field.description ? `${field.label}: ${field.description}` : field.label}
      className="q-ask-other"
      data-input={field.id}
      disabled={disabled}
      field={field}
      onChange={onChange}
      placeholder={`${field.label}…`}
      value={value}
    />
  );
}

/**
 * Text, not type="number": a number input reports "" for text it can't read, so a typo would be sent as no answer.
 * The box keeps what was typed ("1." on the way to "1.5"); the answer is the number it reads, or the text,
 * which validation then calls out as "Enter a number."
 */
function NumberInput({ field, onChange, value, ...rest }: Omit<InputHTMLAttributes<HTMLInputElement>, "onChange" | "value"> & {
  "data-input"?: string;
  field: Extract<ElicitationField, { kind: "number" | "integer" }>;
  onChange: (value: ElicitationValue | undefined) => void;
  value: ElicitationValue | undefined;
}) {
  const [text, setText] = useState(() => value === undefined ? "" : String(value));
  // A keypad without a minus key would make a negative answer impossible, so it is only used when none is allowed.
  const keypad = field.minimum !== undefined && field.minimum >= 0 ? (field.kind === "integer" ? "numeric" : "decimal") : "text";
  return (
    <input
      {...rest}
      autoComplete="off"
      className="q-ask-input"
      enterKeyHint="next"
      inputMode={keypad}
      onChange={(event) => { setText(event.currentTarget.value); onChange(readNumber(event.currentTarget.value)); }}
      onKeyDown={nextOnEnter}
      type="text"
      value={text}
    />
  );
}

/** A one-line text answer in the field's own format; Enter moves on instead of sending the form. */
function TextInput({ className = "q-ask-input", field, onChange, value, ...rest }: Omit<InputHTMLAttributes<HTMLInputElement>, "onChange" | "value"> & {
  "data-input"?: string;
  field: StringField;
  onChange: (text: string) => void;
  value: ElicitationValue | undefined;
}) {
  const format = field.format;
  return (
    <input
      {...rest}
      autoCapitalize={format === "email" || format === "uri" ? "off" : undefined}
      className={className}
      enterKeyHint="next"
      inputMode={format === "email" ? "email" : format === "uri" ? "url" : undefined}
      maxLength={field.max_length}
      onChange={(event) => onChange(event.currentTarget.value)}
      onKeyDown={nextOnEnter}
      type={format === "email" ? "email" : format === "uri" ? "url" : format === "date" ? "date" : format === "date-time" ? "datetime-local" : "text"}
      value={typeof value === "string" ? value : ""}
    />
  );
}

/**
 * Enter on a phone keyboard would submit the whole form, answering every question left empty.
 * It moves to the next field instead; only Submit sends.
 */
function nextOnEnter(event: KeyboardEvent<HTMLInputElement>) {
  if (event.key !== "Enter" || event.nativeEvent.isComposing) return;
  event.preventDefault();
  const form = event.currentTarget.form;
  if (!form) return;
  const fields = [...form.querySelectorAll<HTMLElement>("input:not([type=radio]):not([type=checkbox]), select, textarea")].filter((element) => !(element as HTMLInputElement).disabled);
  const next = fields[fields.indexOf(event.currentTarget) + 1];
  if (next) next.focus();
  else event.currentTarget.blur();
}

/** A comma or a dot both make a decimal; text that is not a number stays text, so validation can say so. */
function readNumber(raw: string): ElicitationValue | undefined {
  const text = raw.trim();
  if (!text) return undefined;
  const number = Number(text.replace(",", "."));
  return Number.isFinite(number) && /^[-+]?(\d+[.,]?\d*|[.,]\d+)(e[-+]?\d+)?$/i.test(text) ? number : raw;
}

function pickLimits(min?: number, max?: number) {
  if (min && max) return min === max ? `Choose ${min}` : `Choose ${min} to ${max}`;
  if (min) return `Choose at least ${min}`;
  if (max) return `Choose up to ${max}`;
  return undefined;
}

/**
 * A Question that is over stays in Chat as a quiet record: what was asked and what was answered,
 * in the same words and order as the card that asked it.
 */
export function PhoneQuestionDone({ elicitation }: { elicitation: ElicitationMessage }) {
  const [all, setAll] = useState(false);
  const root = useRef<HTMLElement>(null);
  const list = useRef<HTMLDListElement>(null);
  const changed = useContext(ChatContentSizeChangeContext);
  const pauseFollowing = useContext(ChatPauseFollowingContext);
  // Like the Allow card's long command: the record's top stays where it is, and the rows slide out below it.
  const anchor = useRef<number | undefined>(undefined);
  const grownFrom = useRef<number | undefined>(undefined);
  const toggle = () => {
    const element = list.current;
    anchor.current = root.current?.getBoundingClientRect().top;
    pauseFollowing?.();
    if (!element || matchMedia("(prefers-reduced-motion: reduce)").matches) { setAll(!all); return; }
    if (!all) {
      grownFrom.current = element.offsetHeight;
      setAll(true);
      return;
    }
    const lastKept = element.children[2] as HTMLElement | undefined;
    const closedHeight = lastKept ? lastKept.getBoundingClientRect().bottom - element.getBoundingClientRect().top : 0;
    slide(element, element.offsetHeight, closedHeight, () => setAll(false));
  };
  useLayoutEffect(() => {
    const element = list.current;
    if (!element) return;
    if (all && grownFrom.current !== undefined) slide(element, grownFrom.current, element.offsetHeight);
    // The closing slide held its end height; with the rows gone the list is its own height again.
    if (!all) { element.style.maxHeight = ""; element.style.overflow = ""; }
    grownFrom.current = undefined;
    if (root.current) changed?.(root.current);
    const chat = root.current?.closest(".message-list");
    if (anchor.current === undefined || !chat || !root.current) return;
    chat.scrollTop += root.current.getBoundingClientRect().top - anchor.current;
    anchor.current = undefined;
  }, [all, changed]);
  const answered = elicitation.state === "resolved";
  const groups = groupFields(elicitation.fields);
  // An "Other" answer is shown under the question it belongs to.
  const several = asksEach(groups);
  const rows: { id: string; name: string; values: string[]; own?: string }[] = [];
  for (const answer of elicitation.answers ?? []) {
    const group = groups.find((item) => item.field.id === answer.field_id || item.other?.id === answer.field_id);
    const field = group?.field;
    const id = field?.id ?? answer.field_id;
    let row = rows.find((item) => item.id === id);
    if (!row) {
      row = { id, name: field ? (several && field.description ? field.description : field.label) : answer.label, values: [] };
      rows.push(row);
    }
    // A written answer is the person's own words, shown apart so it can't read as one of the options.
    if (group?.other?.id === answer.field_id) row.own = String(answer.value);
    else row.values.push(shownValue(answer.value, field));
  }
  // A "Show all" button for one hidden row would take as much room as the row.
  const shown = all || rows.length <= 4 ? rows : rows.slice(0, 3);
  const failed = elicitation.state === "error";
  return (
    <section ref={root} aria-label={answered ? "Question answered" : failed ? "Question unavailable" : "Question closed"} className="question-card q-done" data-state={elicitation.state}>
      <header className="q-ask-head">
        {answered ? <Check aria-hidden="true" size={16} /> : <CircleX aria-hidden="true" size={16} />}
        <span className="q-ask-kind">{answered ? (rows.length ? "Answered" : "Sent without an answer") : failed ? "Could not be answered" : "Closed without an answer"}</span>
      </header>
      <p className="q-done-asked">{elicitation.prompt}</p>
      {answered && shown.length ? (
        <dl className="q-done-answers" id={`${elicitation.request_id}-answers`} ref={list}>
          {shown.map((row) => (
            <div key={row.id}>
              {rows.length > 1 || groups.length > 1 ? <dt>{row.name}</dt> : null}
              {row.values.length ? <dd>{row.values.join(", ")}</dd> : null}
              {row.own !== undefined ? <dd className="q-done-own"><span>Other: </span>“{row.own}”</dd> : null}
            </div>
          ))}
        </dl>
      ) : null}
      {/* The header already says what happened; the note is only for a reason the server gave. */}
      {!answered && (failed ? elicitation.error : elicitation.resolution_message) ? <p className="q-done-note">{failed ? elicitation.error : elicitation.resolution_message}</p> : null}
      {rows.length > 4 ? <button aria-controls={`${elicitation.request_id}-answers`} aria-expanded={all} className="q-done-more" onClick={toggle} type="button">{all ? "Show less" : `Show all ${rows.length}`}</button> : null}
    </section>
  );
}

function shownValue(value: ElicitationValue, field?: ElicitationField) {
  if (typeof value === "boolean") return value ? "Yes" : "No";
  if (typeof value === "string" && field?.kind === "string" && (field.format === "date" || field.format === "date-time")) {
    // A bare date is read as local midnight, so it shows as the same day in every time zone.
    const date = new Date(field.format === "date" ? `${value}T00:00` : value);
    if (!Number.isNaN(date.getTime())) {
      return field.format === "date"
        ? date.toLocaleDateString(undefined, { dateStyle: "medium" })
        : date.toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
    }
  }
  const label = (item: string) => field && (field.kind === "singleSelect" || field.kind === "multiSelect") ? field.options.find((option) => option.value === item)?.label ?? item : item;
  return Array.isArray(value) ? value.map(label).join(", ") : label(String(value));
}
