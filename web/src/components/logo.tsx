/**
 * The app mark: two shapes turned four times. Same drawing as `apps/desktop/icons/icon.svg`,
 * in the text colour, so it follows the theme. Decorative: the name is in the window title.
 */
const SHAPES =
  "M305.2 276.4A313.5 313.5 0 0 1 512 198.5H609.1A12.5 12.5 0 0 1 617.9 219.8L570.9 266.9A26 26 0 0 1 552.5 274.5H512A237.5 237.5 0 0 0 359 330.3ZM385.4 357.8A199.5 199.5 0 0 1 512 312.5H552.5A64 64 0 0 0 597.8 293.8L671.8 219.7A19 19 0 0 1 698.7 219.7L725.6 246.6A19 19 0 0 1 725.6 273.4L651.5 347.5A140 140 0 0 1 552.5 388.5H512A123.5 123.5 0 0 0 421.2 428.3A178 178 0 0 0 385.4 357.8Z";

export function Logo({ className }: { className?: string }) {
  return (
    <svg aria-hidden viewBox="198 198 628 628" fill="currentColor" className={className}>
      {[0, 90, 180, 270].map((turn) => (
        <path key={turn} d={SHAPES} transform={`rotate(${turn} 512 512)`} />
      ))}
    </svg>
  );
}
