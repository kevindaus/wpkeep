/** The same category always gets the same color. */
export function hue(category: string | null): string {
  if (!category) return "hue-none";
  let sum = 0;
  for (const letter of category.toLowerCase()) sum = (sum * 31 + letter.charCodeAt(0)) % 9973;
  return `hue-${sum % 6}`;
}

/** A site's initials in the color of its category. The name stands beside it. */
export function Badge({ name, category }: { name: string; category: string | null }) {
  const words = name.split(/\s+/).filter(Boolean).slice(0, 2);
  return (
    <span aria-hidden="true" className={`badge ${hue(category)}`}>
      {words.map((word) => [...word][0]?.toUpperCase()).join("")}
    </span>
  );
}
