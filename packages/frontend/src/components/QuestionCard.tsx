import { AlertCircle, Check, ChevronDown, CircleX, LoaderCircle } from "lucide-react";
import { Fragment, useState } from "react";
import type {
  ElicitationMessage,
  ElicitationResponse,
  ElicitationValue,
} from "@openaide/app-shell-contracts";
import { QuestionField } from "./QuestionField";
import { PhoneQuestion, PhoneQuestionDone } from "./PhoneQuestion";
import { usePhone } from "./usePhone";
import { RequestWait } from "./timeMarks";
import { initialQuestionValues, submittedQuestionValues, validateQuestionValues, type QuestionValues } from "./questionFormModel";

export type QuestionResponseState = { responding: boolean; error?: string };

export function QuestionCard({
  elicitation,
  onRespond,
  response,
}: {
  elicitation: ElicitationMessage;
  onRespond: (requestId: string, response: ElicitationResponse) => void;
  response?: QuestionResponseState;
}) {
  const phone = usePhone();
  if (elicitation.state !== "pending") return phone ? <PhoneQuestionDone elicitation={elicitation} /> : <ResolvedQuestion elicitation={elicitation} />;
  if (phone) return <PhoneQuestion elicitation={elicitation} onRespond={onRespond} response={response} />;
  return <PendingQuestion elicitation={elicitation} onRespond={onRespond} response={response} />;
}

function PendingQuestion({
  elicitation,
  onRespond,
  response,
}: {
  elicitation: ElicitationMessage;
  onRespond: (requestId: string, response: ElicitationResponse) => void;
  response?: QuestionResponseState;
}) {
  const [values, setValues] = useState<QuestionValues>(() => initialQuestionValues(elicitation.fields));
  const [errors, setErrors] = useState<Record<string, string>>({});
  const responding = response?.responding ?? false;
  const requestId = elicitation.app_server_request_id ?? elicitation.request_id;
  const change = (fieldId: string, value: ElicitationValue | undefined) => {
    setValues((current) => ({ ...current, [fieldId]: value }));
    setErrors((current) => {
      if (!current[fieldId]) return current;
      const next = { ...current };
      delete next[fieldId];
      return next;
    });
  };
  const submit = () => {
    const nextErrors = validateQuestionValues(elicitation.fields, values);
    setErrors(nextErrors);
    if (Object.keys(nextErrors).length) return;
    onRespond(requestId, { action: "submit", content: submittedQuestionValues(values) });
  };
  return (
    <form
      aria-busy={responding}
      aria-label="Question"
      className="question-card"
      noValidate
      onSubmit={(event) => { event.preventDefault(); submit(); }}
    >
      <QuestionHeader icon="pending" prompt={elicitation.prompt} requestedAt={elicitation.requested_at} status={responding ? "Responding" : "Waiting"} />
      <div className="question-fields">
        {elicitation.fields.map((field) => (
          <QuestionField
            disabled={responding}
            error={errors[field.id]}
            field={field}
            key={field.id}
            onChange={(value) => change(field.id, value)}
            value={values[field.id]}
          />
        ))}
      </div>
      <div className="question-actions">
        <button className="primary" disabled={responding} type="submit">
          {responding ? <><LoaderCircle aria-hidden="true" size={13} />Submitting</> : "Submit"}
        </button>
        <button disabled={responding} onClick={() => onRespond(requestId, { action: "cancel" })} type="button">
          Cancel
        </button>
      </div>
      {response?.error ? <p className="question-response-error" role="alert">{response.error}</p> : null}
    </form>
  );
}

type SavedAnswer = NonNullable<ElicitationMessage["answers"]>[number];

// Codex saves a companion note as a separate field, numbering the suffix on ID collisions.
function isCompanionNote(answer: SavedAnswer, previous?: SavedAnswer) {
  return previous && answer.label === "Additional answer or note"
    && answer.field_id.replace(/_note\d*$/, "") === previous.field_id;
}

function QuestionLabel({ label }: { label: string }) {
  // Numbered prompts can include the entire scenario after the question on the same line.
  const numbered = label.match(/^(?:❓\uFE0F?\s*)?(Q\d+\s*—\s*[^?\n]+\?)(?:\s+([\s\S]*))?$/);
  if (!numbered) return <>{label}</>;
  return <>{numbered[1]}{numbered[2] && <span>{numbered[2]}</span>}</>;
}

function ResolvedQuestion({ elicitation }: { elicitation: ElicitationMessage }) {
  const [expanded, setExpanded] = useState(false);
  const answered = elicitation.state === "resolved";
  const failed = elicitation.state === "error";
  const answers = elicitation.answers ?? [];
  // Keep the three-answer preview from cutting a note off from its answer.
  const limit = answers[3] && isCompanionNote(answers[3], answers[2]) ? 4 : 3;
  const shownAnswers = expanded ? answers : answers.slice(0, limit);
  const answerCount = `${answers.length} ${answers.length === 1 ? "answer" : "answers"}`;
  if (answered) {
    return (
      <section aria-label="Question answered" className="question-card question-card-resolved resolved">
        <QuestionHeader icon="answered" prompt={answerCount} status="Question answered" />
        {shownAnswers.length ? (
          <div className="question-answer-preview">
            <dl>
              {shownAnswers.map((answer, index) => {
                const note = isCompanionNote(answer, answers[index - 1]);
                return (
                  <Fragment key={answer.field_id}>
                    <dt className={note ? "question-note-label" : undefined}>
                      {note ? answer.label : <QuestionLabel label={answer.label} />}
                    </dt>
                    <dd>
                      {!note && <Check aria-hidden="true" size={16} />}
                      {displayAnswer(answer.value)}
                    </dd>
                  </Fragment>
                );
              })}
            </dl>
            {answers.length > limit ? (
              <button aria-expanded={expanded} onClick={() => setExpanded((current) => !current)} type="button">
                <span>{expanded ? "Show less" : "Show all"}</span>
                <ChevronDown aria-hidden="true" size={14} />
              </button>
            ) : null}
          </div>
        ) : null}
      </section>
    );
  }

  const title = failed ? "Question unavailable" : "Question closed";
  const detail = failed
    ? (elicitation.error ?? "The question could not be answered")
    : (elicitation.resolution_message ?? "Closed without response");
  return (
    <section aria-label={title} className={`question-card question-card-resolved ${elicitation.state}`}>
      <QuestionHeader icon={failed ? "error" : "closed"} prompt={detail} status={title} />
    </section>
  );
}

function QuestionHeader({
  icon,
  prompt,
  requestedAt,
  status,
}: {
  icon: "pending" | "answered" | "closed" | "error";
  prompt: string;
  /** When the pending Question was opened, so its header can show how long it has waited. */
  requestedAt?: string;
  status: string;
}) {
  return (
    <header className="question-heading">
      <QuestionSymbol icon={icon} />
      <span className="question-heading-copy">
        <strong>{status === "Waiting" || status === "Responding" ? "Question" : status}</strong>
        <small>{prompt}</small>
      </span>
      {status === "Waiting" && requestedAt
        ? <RequestWait className="question-state" label="Waiting" since={requestedAt} />
        : (status === "Waiting" || status === "Responding") ? <span className="question-state">{status}</span> : null}
    </header>
  );
}

function QuestionSymbol({ icon }: { icon: "pending" | "answered" | "closed" | "error" }) {
  return (
    <span className={`question-symbol ${icon}`} aria-hidden="true">
      {icon === "answered" ? <Check size={13} /> : icon === "closed" ? <CircleX size={13} /> : icon === "error" ? <AlertCircle size={13} /> : "?"}
    </span>
  );
}

function displayAnswer(value: ElicitationValue) {
  if (Array.isArray(value)) return value.join(", ");
  if (typeof value === "boolean") return value ? "Yes" : "No";
  return String(value);
}
