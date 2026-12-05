import { RollingText } from "./RollingText";

/**
 * A short figure such as "31%" or "9% left" where only the characters that changed
 * roll, counted from the right so the ones place stays the ones place: 31% becoming 32% moves the
 * 2 alone, the way Family's amounts and NumberFlow do it.
 */
export function RollingDigits({ text }: { text: string }) {
  const characters = [...text];
  return (
    // Read as one figure: each leaving character is aria-hidden, so the characters left in the tree
    // spell the current text.
    <span className="rolling-digits">
      {characters.map((character, index) => (
        <RollingText key={characters.length - index} text={character === " " ? " " : character} />
      ))}
    </span>
  );
}
