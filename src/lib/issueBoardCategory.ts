/** Category labels and board filtering. Preset names stay in i18n until renamed. */

export const CATEGORY_SWATCHES = [
  "slate",
  "blue",
  "green",
  "amber",
  "gray",
  "violet",
  "rose",
  "teal",
] as const;

export const BUILTIN_CATEGORY_IDS = [
  "requirement",
  "design",
  "development",
  "bugfix",
  "other",
] as const;

const BUILTIN = new Set<string>(BUILTIN_CATEGORY_IDS);

export function isBuiltinCategory(id: string) {
  return BUILTIN.has(id);
}

export function categoryLabel(
  tr: (key: string) => string,
  category: { id: string; name: string },
) {
  const custom = category.name.trim();
  if (custom) return custom;
  if (isBuiltinCategory(category.id)) return tr(`issueBoard.category.${category.id}`);
  return category.id;
}

/** Built-in ids keep a card silhouette. Anything else follows its swatch. */
export function categoryKind(categoryId: string | null | undefined) {
  if (categoryId && isBuiltinCategory(categoryId)) return categoryId;
  return "custom";
}

export function categorySwatch(
  categories: { id: string; swatch: string }[],
  categoryId: string | null | undefined,
) {
  const swatch = categories.find((item) => item.id === categoryId)?.swatch ?? "";
  return (CATEGORY_SWATCHES as readonly string[]).includes(swatch) ? swatch : "gray";
}

export function filterIssuesByCategory<T extends { categoryId?: string | null }>(
  issues: T[],
  categoryId: string,
) {
  if (!categoryId || categoryId === "all") return issues;
  return issues.filter((issue) => issue.categoryId === categoryId);
}
