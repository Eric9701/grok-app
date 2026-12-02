/**
 * Preview-find Esc ownership. The capture-phase shortcut listener lives on
 * document and is registered before the find bar, so it reads this flag
 * instead of React state on the workbench shell.
 */

type PreviewFindLayer = {
  isOpen: () => boolean;
  close: () => void;
};

let registered: PreviewFindLayer | null = null;

export function registerPreviewFindLayer(layer: PreviewFindLayer | null): void {
  registered = layer;
}

export function isPreviewFindLayerOpen(): boolean {
  return registered?.isOpen() === true;
}

export function closePreviewFindLayer(): void {
  if (registered?.isOpen()) registered.close();
}
