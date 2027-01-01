// The ribbon: tabs, groups, and every control that changes the document.
//
// Plan reference: MASTER-PLAN.md §12.7.
//
// The ribbon is deliberately split from the editor page. The page owns the
// document and the behaviour; this file owns the presentation and talks to the
// page only through [WordEditorApi]. That keeps a 400-line widget tree out of
// the state class, and it means every control here is a call the editor can
// actually service — a ribbon button that does nothing is worse than no button.
//
// Controls are disabled, not hidden, when they need a paragraph and none is
// selected: a control that disappears teaches the user nothing, while a greyed
// one with a tooltip says what it needs.

import 'package:flutter/material.dart';

import '../../../bridge/core_types.dart';
import 'word_layout.dart';
import 'word_ruler.dart';

/// Everything the ribbon can ask the editor to do.
///
/// Implemented by the editor page's state. Every method here corresponds to
/// something the core supports today.
abstract class WordEditorApi {
  // --- what the ribbon shows as active ---

  /// Formatting of the current selection, or of the paragraph the caret is in.
  WordRunFormat get activeRunFormat;

  /// Paragraph formatting at the caret, or null when nothing is selected.
  WordParaFormat? get activeParaFormat;

  bool get hasSelection;
  bool get canUndo;
  bool get canRedo;
  bool get isDirty;
  bool get showRuler;
  bool get showNavigator;
  double get zoom;
  WordPageSetup get pageSetup;
  RulerUnits get units;

  /// The document's own style definitions, so the gallery offers its styles
  /// rather than ours. Null when it has none we could read.
  WordStyles? get documentStyles;

  // --- file ---
  void saveCopy();
  void printPreview();

  // --- history ---
  void undo();
  void redo();

  // --- character formatting ---
  void applyFormat(WordFormatPatch patch);
  void toggleBold();
  void toggleItalic();
  void toggleUnderline();
  void toggleStrike();
  void growFont();
  void shrinkFont();
  void setFontFamily(String family);
  void setFontSize(double points);
  void setTextColour(String hex);
  void setHighlight(String name);
  void setVertAlign(WordVertAlign vert);
  void clearFormatting();

  // --- paragraph formatting ---
  void setAlignment(WordAlign align);
  void setList(WordListKind list);
  void changeIndent(int deltaTwips);
  void setLineSpacing(double multiple);
  void setSpaceAfter(int twips);
  void applyStyle(String styleId);

  // --- structure ---
  void insertParagraph();
  void insertHeading(int level);
  void insertPicture();
  void deleteParagraph();

  // --- layout ---
  void setPaperSize(WordPageSetup size);
  void toggleOrientation();
  void setMarginPreset(int twips);
  void openPageSetup();

  // --- tools ---
  void openFindReplace();
  void showWordCount();
  void showDocumentInfo();

  // --- view ---
  void setZoom(double zoom);
  void fitWidth();
  void toggleRuler();
  void toggleNavigator();
  void setUnits(RulerUnits units);
}

/// The ribbon's tabs, in Word's order.
enum RibbonTab {
  home('Home'),
  insert('Insert'),
  layout('Page Layout'),
  review('Review'),
  view('View');

  const RibbonTab(this.label);
  final String label;
}

/// The tab strip plus the active tab's controls.
class WordRibbon extends StatelessWidget {
  const WordRibbon({
    super.key,
    required this.api,
    required this.tab,
    required this.onTabChanged,
    required this.collapsed,
    required this.onToggleCollapsed,
  });

  final WordEditorApi api;
  final RibbonTab tab;
  final ValueChanged<RibbonTab> onTabChanged;

  /// A collapsed ribbon keeps the tabs but hides the controls, which is what
  /// people do on a laptop screen once they know the shortcuts.
  final bool collapsed;
  final VoidCallback onToggleCollapsed;

  static const double barHeight = 34;
  static const double bodyHeight = 96;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        _tabStrip(theme),
        if (!collapsed)
          Container(
            height: bodyHeight,
            width: double.infinity,
            decoration: BoxDecoration(
              color: theme.colorScheme.surfaceContainerLow,
              border: Border(bottom: BorderSide(color: theme.dividerColor)),
            ),
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              padding: const EdgeInsets.symmetric(horizontal: 8),
              child: _body(context),
            ),
          ),
      ],
    );
  }

  Widget _tabStrip(ThemeData theme) => Container(
        height: barHeight,
        decoration: BoxDecoration(
          color: theme.colorScheme.surfaceContainer,
          border: Border(bottom: BorderSide(color: theme.dividerColor)),
        ),
        child: Row(
          children: [
            const SizedBox(width: 4),
            for (final t in RibbonTab.values) _tab(theme, t),
            const Spacer(),
            IconButton(
              tooltip: collapsed ? 'Show the ribbon' : 'Collapse the ribbon',
              onPressed: onToggleCollapsed,
              iconSize: 16,
              visualDensity: VisualDensity.compact,
              icon: Icon(collapsed ? Icons.expand_more : Icons.expand_less),
            ),
          ],
        ),
      );

  Widget _tab(ThemeData theme, RibbonTab t) {
    final active = t == tab;
    return InkWell(
      onTap: () => onTabChanged(t),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 14),
        alignment: Alignment.center,
        decoration: BoxDecoration(
          border: Border(
            bottom: BorderSide(
              color: active ? theme.colorScheme.primary : Colors.transparent,
              width: 2,
            ),
          ),
        ),
        child: Text(
          t.label,
          style: theme.textTheme.labelLarge?.copyWith(
            color: active ? theme.colorScheme.primary : theme.colorScheme.onSurface,
            fontWeight: active ? FontWeight.w600 : FontWeight.w400,
          ),
        ),
      ),
    );
  }

  Widget _body(BuildContext context) => switch (tab) {
        RibbonTab.home => _HomeTab(api: api),
        RibbonTab.insert => _InsertTab(api: api),
        RibbonTab.layout => _LayoutTab(api: api),
        RibbonTab.review => _ReviewTab(api: api),
        RibbonTab.view => _ViewTab(api: api),
      };
}

// ---------------------------------------------------------------------------
// Tabs
// ---------------------------------------------------------------------------

class _HomeTab extends StatelessWidget {
  const _HomeTab({required this.api});

  final WordEditorApi api;

  @override
  Widget build(BuildContext context) {
    final fmt = api.activeRunFormat;
    final para = api.activeParaFormat;
    final enabled = para != null;

    return Row(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        RibbonGroup(
          label: 'Undo',
          children: [
            RibbonTall(
              icon: Icons.undo,
              label: 'Undo',
              tooltip: 'Undo  (Ctrl+Z)',
              onPressed: api.canUndo ? api.undo : null,
            ),
            RibbonTall(
              icon: Icons.redo,
              label: 'Redo',
              tooltip: 'Redo  (Ctrl+Y)',
              onPressed: api.canRedo ? api.redo : null,
            ),
            RibbonTall(
              icon: Icons.save_outlined,
              label: 'Save',
              tooltip: 'Save a copy  (Ctrl+S)',
              onPressed: api.isDirty ? api.saveCopy : null,
            ),
          ],
        ),
        RibbonGroup(
          label: 'Font',
          children: [
            Column(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                Row(
                  children: [
                    _FontFamilyBox(api: api, value: fmt.font, enabled: enabled),
                    const SizedBox(width: 4),
                    _FontSizeBox(api: api, value: fmt.pointSize, enabled: enabled),
                    const SizedBox(width: 4),
                    RibbonIcon(
                      icon: Icons.text_increase,
                      tooltip: 'Grow font  (Ctrl+Shift+>)',
                      onPressed: enabled ? api.growFont : null,
                    ),
                    RibbonIcon(
                      icon: Icons.text_decrease,
                      tooltip: 'Shrink font  (Ctrl+Shift+<)',
                      onPressed: enabled ? api.shrinkFont : null,
                    ),
                    RibbonIcon(
                      icon: Icons.format_clear,
                      tooltip: 'Clear all formatting',
                      onPressed: enabled ? api.clearFormatting : null,
                    ),
                  ],
                ),
                const SizedBox(height: 4),
                Row(
                  children: [
                    RibbonIcon(
                      icon: Icons.format_bold,
                      tooltip: 'Bold  (Ctrl+B)',
                      active: fmt.bold,
                      onPressed: enabled ? api.toggleBold : null,
                    ),
                    RibbonIcon(
                      icon: Icons.format_italic,
                      tooltip: 'Italic  (Ctrl+I)',
                      active: fmt.italic,
                      onPressed: enabled ? api.toggleItalic : null,
                    ),
                    RibbonIcon(
                      icon: Icons.format_underline,
                      tooltip: 'Underline  (Ctrl+U)',
                      active: fmt.underline,
                      onPressed: enabled ? api.toggleUnderline : null,
                    ),
                    RibbonIcon(
                      icon: Icons.strikethrough_s,
                      tooltip: 'Strikethrough',
                      active: fmt.strike,
                      onPressed: enabled ? api.toggleStrike : null,
                    ),
                    RibbonIcon(
                      icon: Icons.superscript,
                      tooltip: 'Superscript',
                      active: fmt.vert == WordVertAlign.superscript,
                      onPressed: enabled
                          ? () => api.setVertAlign(
                                fmt.vert == WordVertAlign.superscript
                                    ? WordVertAlign.baseline
                                    : WordVertAlign.superscript,
                              )
                          : null,
                    ),
                    RibbonIcon(
                      icon: Icons.subscript,
                      tooltip: 'Subscript',
                      active: fmt.vert == WordVertAlign.subscript,
                      onPressed: enabled
                          ? () => api.setVertAlign(
                                fmt.vert == WordVertAlign.subscript
                                    ? WordVertAlign.baseline
                                    : WordVertAlign.subscript,
                              )
                          : null,
                    ),
                    _HighlightButton(api: api, enabled: enabled, current: fmt.highlight),
                    _TextColourButton(api: api, enabled: enabled, current: fmt.color),
                  ],
                ),
              ],
            ),
          ],
        ),
        RibbonGroup(
          label: 'Paragraph',
          children: [
            Column(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                Row(
                  children: [
                    RibbonIcon(
                      icon: Icons.format_list_bulleted,
                      tooltip: 'Bullets',
                      active: para?.list == WordListKind.bullet,
                      onPressed: enabled
                          ? () => api.setList(para.list == WordListKind.bullet
                              ? WordListKind.none
                              : WordListKind.bullet)
                          : null,
                    ),
                    RibbonIcon(
                      icon: Icons.format_list_numbered,
                      tooltip: 'Numbering',
                      active: para?.list == WordListKind.number,
                      onPressed: enabled
                          ? () => api.setList(para.list == WordListKind.number
                              ? WordListKind.none
                              : WordListKind.number)
                          : null,
                    ),
                    RibbonIcon(
                      icon: Icons.format_indent_decrease,
                      tooltip: 'Decrease indent',
                      onPressed: enabled ? () => api.changeIndent(-360) : null,
                    ),
                    RibbonIcon(
                      icon: Icons.format_indent_increase,
                      tooltip: 'Increase indent',
                      onPressed: enabled ? () => api.changeIndent(360) : null,
                    ),
                    _LineSpacingButton(api: api, enabled: enabled),
                  ],
                ),
                const SizedBox(height: 4),
                Row(
                  children: [
                    RibbonIcon(
                      icon: Icons.format_align_left,
                      tooltip: 'Align left  (Ctrl+L)',
                      active: para?.align == WordAlign.left,
                      onPressed: enabled ? () => api.setAlignment(WordAlign.left) : null,
                    ),
                    RibbonIcon(
                      icon: Icons.format_align_center,
                      tooltip: 'Centre  (Ctrl+E)',
                      active: para?.align == WordAlign.center,
                      onPressed:
                          enabled ? () => api.setAlignment(WordAlign.center) : null,
                    ),
                    RibbonIcon(
                      icon: Icons.format_align_right,
                      tooltip: 'Align right  (Ctrl+R)',
                      active: para?.align == WordAlign.right,
                      onPressed: enabled ? () => api.setAlignment(WordAlign.right) : null,
                    ),
                    RibbonIcon(
                      icon: Icons.format_align_justify,
                      tooltip: 'Justify  (Ctrl+J)',
                      active: para?.align == WordAlign.justify,
                      onPressed:
                          enabled ? () => api.setAlignment(WordAlign.justify) : null,
                    ),
                    _SpacingAfterButton(api: api, enabled: enabled),
                  ],
                ),
              ],
            ),
          ],
        ),
        RibbonGroup(
          label: 'Styles',
          children: [_StylesGallery(api: api, enabled: enabled, current: para?.styleId ?? '')],
        ),
        RibbonGroup(
          label: 'Editing',
          children: [
            RibbonTall(
              icon: Icons.find_replace,
              label: 'Find and\nReplace',
              tooltip: 'Find and replace  (Ctrl+F)',
              onPressed: api.openFindReplace,
            ),
          ],
        ),
      ],
    );
  }
}

class _InsertTab extends StatelessWidget {
  const _InsertTab({required this.api});

  final WordEditorApi api;

  @override
  Widget build(BuildContext context) {
    final enabled = api.activeParaFormat != null;
    return Row(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        RibbonGroup(
          label: 'Illustrations',
          children: [
            RibbonTall(
              icon: Icons.image_outlined,
              label: 'Picture',
              tooltip: 'Insert a picture from this device',
              onPressed: api.insertPicture,
            ),
          ],
        ),
        RibbonGroup(
          label: 'Text',
          children: [
            RibbonTall(
              icon: Icons.add,
              label: 'Paragraph',
              tooltip: 'Insert an empty paragraph below',
              onPressed: api.insertParagraph,
            ),
            RibbonTall(
              icon: Icons.title,
              label: 'Heading 1',
              tooltip: 'Insert a Heading 1 below',
              onPressed: () => api.insertHeading(1),
            ),
            RibbonTall(
              icon: Icons.text_fields,
              label: 'Heading 2',
              tooltip: 'Insert a Heading 2 below',
              onPressed: () => api.insertHeading(2),
            ),
          ],
        ),
        RibbonGroup(
          label: 'Lists',
          children: [
            RibbonTall(
              icon: Icons.format_list_bulleted,
              label: 'Bulleted',
              tooltip: 'Make this paragraph a bulleted list item',
              onPressed: enabled ? () => api.setList(WordListKind.bullet) : null,
            ),
            RibbonTall(
              icon: Icons.format_list_numbered,
              label: 'Numbered',
              tooltip: 'Make this paragraph a numbered list item',
              onPressed: enabled ? () => api.setList(WordListKind.number) : null,
            ),
          ],
        ),
        RibbonGroup(
          label: 'Remove',
          children: [
            RibbonTall(
              icon: Icons.delete_outline,
              label: 'Delete\nparagraph',
              tooltip: 'Delete the selected paragraph',
              onPressed: enabled ? api.deleteParagraph : null,
            ),
          ],
        ),
      ],
    );
  }
}

class _LayoutTab extends StatelessWidget {
  const _LayoutTab({required this.api});

  final WordEditorApi api;

  @override
  Widget build(BuildContext context) {
    final page = api.pageSetup;
    final para = api.activeParaFormat;
    final enabled = para != null;

    return Row(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        RibbonGroup(
          label: 'Page setup',
          children: [
            RibbonMenu(
              icon: Icons.crop_portrait,
              label: 'Size',
              tooltip: 'Paper size',
              items: const [
                (value: 'a4', label: 'A4  210 × 297 mm'),
                (value: 'letter', label: 'Letter  8.5 × 11 in'),
                (value: 'legal', label: 'Legal  8.5 × 14 in'),
                (value: 'a5', label: 'A5  148 × 210 mm'),
              ],
              onSelected: (value) => api.setPaperSize(switch (value) {
                'letter' => WordPageSetup.letter,
                'legal' => WordPageSetup.legal,
                'a5' => WordPageSetup.a5,
                _ => WordPageSetup.a4,
              }),
            ),
            RibbonTall(
              icon: page.landscape ? Icons.crop_landscape : Icons.crop_portrait,
              label: page.landscape ? 'Landscape' : 'Portrait',
              tooltip: 'Switch page orientation',
              onPressed: api.toggleOrientation,
            ),
            RibbonMenu(
              icon: Icons.space_dashboard_outlined,
              label: 'Margins',
              tooltip: 'Page margins',
              items: const [
                (value: '1440', label: 'Normal  1 in'),
                (value: '720', label: 'Narrow  0.5 in'),
                (value: '1080', label: 'Moderate  0.75 in'),
                (value: '2880', label: 'Wide  2 in'),
                (value: 'custom', label: 'Custom margins…'),
              ],
              onSelected: (value) => value == 'custom'
                  ? api.openPageSetup()
                  : api.setMarginPreset(int.parse(value)),
            ),
          ],
        ),
        RibbonGroup(
          label: 'Paragraph',
          children: [
            _Stepper(
              label: 'Indent left',
              value: para?.indentLeft ?? 0,
              enabled: enabled,
              onChanged: (v) => api.changeIndent(v - (para?.indentLeft ?? 0)),
            ),
            _Stepper(
              label: 'Space after',
              value: para?.spaceAfter ?? 0,
              enabled: enabled,
              step: 60,
              onChanged: api.setSpaceAfter,
            ),
          ],
        ),
      ],
    );
  }
}

class _ReviewTab extends StatelessWidget {
  const _ReviewTab({required this.api});

  final WordEditorApi api;

  @override
  Widget build(BuildContext context) => Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          RibbonGroup(
            label: 'Proofing',
            children: [
              RibbonTall(
                icon: Icons.numbers,
                label: 'Word\ncount',
                tooltip: 'Words, characters and paragraphs',
                onPressed: api.showWordCount,
              ),
              RibbonTall(
                icon: Icons.find_replace,
                label: 'Find and\nReplace',
                tooltip: 'Find and replace  (Ctrl+F)',
                onPressed: api.openFindReplace,
              ),
            ],
          ),
          RibbonGroup(
            label: 'Document',
            children: [
              RibbonTall(
                icon: Icons.info_outline,
                label: 'What will\nbe saved',
                tooltip: 'What this editor keeps and what it cannot',
                onPressed: api.showDocumentInfo,
              ),
              RibbonTall(
                icon: Icons.print_outlined,
                label: 'Print\npreview',
                tooltip: 'Page layout at 100%',
                onPressed: api.printPreview,
              ),
            ],
          ),
        ],
      );
}

class _ViewTab extends StatelessWidget {
  const _ViewTab({required this.api});

  final WordEditorApi api;

  @override
  Widget build(BuildContext context) => Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          RibbonGroup(
            label: 'Show',
            children: [
              RibbonTall(
                icon: Icons.straighten,
                label: 'Ruler',
                tooltip: 'Show or hide the ruler',
                active: api.showRuler,
                onPressed: api.toggleRuler,
              ),
              RibbonTall(
                icon: Icons.list_alt,
                label: 'Navigation',
                tooltip: 'Show or hide the heading navigator',
                active: api.showNavigator,
                onPressed: api.toggleNavigator,
              ),
              RibbonMenu(
                icon: Icons.straighten,
                label: 'Units',
                tooltip: 'Ruler units',
                items: const [
                  (value: 'in', label: 'Inches'),
                  (value: 'cm', label: 'Centimetres'),
                ],
                onSelected: (v) => api.setUnits(
                    v == 'cm' ? RulerUnits.centimetres : RulerUnits.inches),
              ),
            ],
          ),
          RibbonGroup(
            label: 'Zoom',
            children: [
              RibbonTall(
                icon: Icons.fit_screen,
                label: 'Fit width',
                tooltip: 'Fit the page to the window',
                onPressed: api.fitWidth,
              ),
              RibbonTall(
                icon: Icons.zoom_out_map,
                label: '100%',
                tooltip: 'Actual size',
                onPressed: () => api.setZoom(1.0),
              ),
              RibbonMenu(
                icon: Icons.zoom_in,
                label: 'Zoom',
                tooltip: 'Zoom level',
                items: const [
                  (value: '0.5', label: '50%'),
                  (value: '0.75', label: '75%'),
                  (value: '1.0', label: '100%'),
                  (value: '1.25', label: '125%'),
                  (value: '1.5', label: '150%'),
                  (value: '2.0', label: '200%'),
                ],
                onSelected: (v) => api.setZoom(double.parse(v)),
              ),
            ],
          ),
        ],
      );
}

// ---------------------------------------------------------------------------
// Building blocks
// ---------------------------------------------------------------------------

/// A labelled group of controls, with the divider that separates it.
class RibbonGroup extends StatelessWidget {
  const RibbonGroup({super.key, required this.label, required this.children});

  final String label;
  final List<Widget> children;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Row(
      children: [
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 6),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Expanded(
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.center,
                  children: children,
                ),
              ),
              Padding(
                padding: const EdgeInsets.only(bottom: 2),
                child: Text(
                  label,
                  style: theme.textTheme.labelSmall?.copyWith(
                    color: theme.colorScheme.outline,
                    fontSize: 10,
                  ),
                ),
              ),
            ],
          ),
        ),
        Container(width: 1, color: theme.dividerColor),
      ],
    );
  }
}

/// A tall icon-over-label button, as the ribbon's primary actions use.
class RibbonTall extends StatelessWidget {
  const RibbonTall({
    super.key,
    required this.icon,
    required this.label,
    required this.tooltip,
    required this.onPressed,
    this.active = false,
  });

  final IconData icon;
  final String label;
  final String tooltip;
  final VoidCallback? onPressed;
  final bool active;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final enabled = onPressed != null;
    final colour = !enabled
        ? theme.colorScheme.onSurface.withValues(alpha: 0.38)
        : active
            ? theme.colorScheme.primary
            : theme.colorScheme.onSurface;

    return Tooltip(
      message: tooltip,
      child: InkWell(
        onTap: onPressed,
        borderRadius: BorderRadius.circular(4),
        child: Container(
          width: 62,
          padding: const EdgeInsets.symmetric(vertical: 4, horizontal: 2),
          decoration: BoxDecoration(
            color: active
                ? theme.colorScheme.primary.withValues(alpha: 0.12)
                : Colors.transparent,
            borderRadius: BorderRadius.circular(4),
          ),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(icon, size: 20, color: colour),
              const SizedBox(height: 2),
              Text(
                label,
                textAlign: TextAlign.center,
                maxLines: 2,
                style: theme.textTheme.labelSmall?.copyWith(color: colour, height: 1.1),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// A small icon-only toggle, as the font and paragraph rows use.
class RibbonIcon extends StatelessWidget {
  const RibbonIcon({
    super.key,
    required this.icon,
    required this.tooltip,
    required this.onPressed,
    this.active = false,
  });

  final IconData icon;
  final String tooltip;
  final VoidCallback? onPressed;
  final bool active;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Tooltip(
      message: tooltip,
      child: IconButton(
        icon: Icon(icon, size: 18),
        onPressed: onPressed,
        isSelected: active,
        visualDensity: VisualDensity.compact,
        padding: EdgeInsets.zero,
        constraints: const BoxConstraints(minWidth: 30, minHeight: 28),
        style: IconButton.styleFrom(
          backgroundColor: active
              ? theme.colorScheme.primary.withValues(alpha: 0.14)
              : Colors.transparent,
          foregroundColor:
              active ? theme.colorScheme.primary : theme.colorScheme.onSurface,
        ),
      ),
    );
  }
}

/// A tall button that opens a menu.
class RibbonMenu extends StatelessWidget {
  const RibbonMenu({
    super.key,
    required this.icon,
    required this.label,
    required this.tooltip,
    required this.items,
    required this.onSelected,
  });

  final IconData icon;
  final String label;
  final String tooltip;
  final List<({String value, String label})> items;
  final ValueChanged<String> onSelected;

  @override
  Widget build(BuildContext context) => PopupMenuButton<String>(
        tooltip: tooltip,
        onSelected: onSelected,
        itemBuilder: (context) => [
          for (final item in items)
            PopupMenuItem(value: item.value, height: 34, child: Text(item.label)),
        ],
        child: RibbonTall(
          icon: icon,
          label: label,
          tooltip: tooltip,
          onPressed: null,
        ),
      );
}

/// The font-family box.
class _FontFamilyBox extends StatelessWidget {
  const _FontFamilyBox({required this.api, required this.value, required this.enabled});

  final WordEditorApi api;
  final String value;
  final bool enabled;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    // An empty value means the run inherits from its style; showing the style's
    // name would be a lie, so it shows the default face in grey instead.
    final display = value.isEmpty ? 'Calibri' : value;
    final known = kFontFamilies.contains(display)
        ? kFontFamilies
        : [display, ...kFontFamilies];

    return _Box(
      width: 132,
      enabled: enabled,
      child: DropdownButtonHideUnderline(
        child: DropdownButton<String>(
          value: display,
          isDense: true,
          isExpanded: true,
          focusColor: Colors.transparent,
          style: theme.textTheme.bodySmall?.copyWith(
            color: value.isEmpty ? theme.colorScheme.outline : theme.colorScheme.onSurface,
          ),
          onChanged: enabled ? (v) => v == null ? null : api.setFontFamily(v) : null,
          items: [
            for (final f in known)
              DropdownMenuItem(
                value: f,
                child: Text(f, style: TextStyle(fontFamily: f, fontSize: 13)),
              ),
          ],
        ),
      ),
    );
  }
}

/// The font-size box.
class _FontSizeBox extends StatelessWidget {
  const _FontSizeBox({required this.api, required this.value, required this.enabled});

  final WordEditorApi api;
  final double? value;
  final bool enabled;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final display = value ?? 11.0;
    final sizes = kFontSizes.contains(display)
        ? kFontSizes
        : ([display, ...kFontSizes]..sort());

    return _Box(
      width: 60,
      enabled: enabled,
      child: DropdownButtonHideUnderline(
        child: DropdownButton<double>(
          value: display,
          isDense: true,
          isExpanded: true,
          focusColor: Colors.transparent,
          style: theme.textTheme.bodySmall?.copyWith(
            color: value == null ? theme.colorScheme.outline : theme.colorScheme.onSurface,
          ),
          onChanged: enabled ? (v) => v == null ? null : api.setFontSize(v) : null,
          items: [
            for (final s in sizes)
              DropdownMenuItem(
                value: s,
                child: Text(
                  s == s.roundToDouble() ? '${s.toInt()}' : '$s',
                  style: const TextStyle(fontSize: 13),
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class _Box extends StatelessWidget {
  const _Box({required this.width, required this.child, required this.enabled});

  final double width;
  final Widget child;
  final bool enabled;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Opacity(
      opacity: enabled ? 1 : 0.5,
      child: Container(
        width: width,
        height: 28,
        padding: const EdgeInsets.symmetric(horizontal: 6),
        decoration: BoxDecoration(
          color: theme.colorScheme.surface,
          border: Border.all(color: theme.dividerColor),
          borderRadius: BorderRadius.circular(3),
        ),
        child: Center(child: child),
      ),
    );
  }
}

/// Text colour, with the swatch under the letter as Word draws it.
class _TextColourButton extends StatelessWidget {
  const _TextColourButton({
    required this.api,
    required this.enabled,
    required this.current,
  });

  final WordEditorApi api;
  final bool enabled;
  final String current;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final swatch = resolveWordColor(current, highlight: false) ??
        theme.colorScheme.onSurface;

    return PopupMenuButton<String>(
      tooltip: 'Text colour',
      enabled: enabled,
      onSelected: api.setTextColour,
      itemBuilder: (context) => [
        for (final c in kTextColourChoices)
          PopupMenuItem(
            value: c.hex,
            height: 34,
            child: Row(
              children: [
                _Swatch(color: resolveWordColor(c.hex, highlight: false)),
                const SizedBox(width: 8),
                Text(c.label),
              ],
            ),
          ),
      ],
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 6),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(Icons.format_color_text, size: 17, color: theme.colorScheme.onSurface),
            Container(width: 18, height: 3, color: swatch),
          ],
        ),
      ),
    );
  }
}

class _HighlightButton extends StatelessWidget {
  const _HighlightButton({
    required this.api,
    required this.enabled,
    required this.current,
  });

  final WordEditorApi api;
  final bool enabled;
  final String current;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final swatch = resolveWordColor(current, highlight: true) ?? Colors.transparent;

    return PopupMenuButton<String>(
      tooltip: 'Highlight',
      enabled: enabled,
      onSelected: api.setHighlight,
      itemBuilder: (context) => [
        for (final h in kHighlightChoices)
          PopupMenuItem(
            value: h.name,
            height: 34,
            child: Row(
              children: [
                _Swatch(color: h.color),
                const SizedBox(width: 8),
                Text(h.label),
              ],
            ),
          ),
        const PopupMenuDivider(),
        const PopupMenuItem(value: '', height: 34, child: Text('No colour')),
      ],
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 6),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(Icons.border_color_outlined, size: 17, color: theme.colorScheme.onSurface),
            Container(
              width: 18,
              height: 3,
              decoration: BoxDecoration(
                color: swatch,
                border: Border.all(color: theme.dividerColor, width: 0.5),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _Swatch extends StatelessWidget {
  const _Swatch({required this.color});

  final Color? color;

  @override
  Widget build(BuildContext context) => Container(
        width: 16,
        height: 16,
        decoration: BoxDecoration(
          color: color ?? Colors.transparent,
          border: Border.all(color: Theme.of(context).dividerColor),
          borderRadius: BorderRadius.circular(2),
        ),
        child: color == null
            ? Icon(Icons.close, size: 12, color: Theme.of(context).colorScheme.outline)
            : null,
      );
}

class _LineSpacingButton extends StatelessWidget {
  const _LineSpacingButton({required this.api, required this.enabled});

  final WordEditorApi api;
  final bool enabled;

  @override
  Widget build(BuildContext context) => PopupMenuButton<double>(
        tooltip: 'Line spacing',
        enabled: enabled,
        onSelected: api.setLineSpacing,
        itemBuilder: (context) => const [
          PopupMenuItem(value: 1.0, height: 34, child: Text('Single')),
          PopupMenuItem(value: 1.15, height: 34, child: Text('1.15')),
          PopupMenuItem(value: 1.5, height: 34, child: Text('1.5')),
          PopupMenuItem(value: 2.0, height: 34, child: Text('Double')),
        ],
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 6),
          child: Icon(
            Icons.format_line_spacing,
            size: 18,
            color: enabled
                ? Theme.of(context).colorScheme.onSurface
                : Theme.of(context).colorScheme.onSurface.withValues(alpha: 0.38),
          ),
        ),
      );
}

class _SpacingAfterButton extends StatelessWidget {
  const _SpacingAfterButton({required this.api, required this.enabled});

  final WordEditorApi api;
  final bool enabled;

  @override
  Widget build(BuildContext context) => PopupMenuButton<int>(
        tooltip: 'Space after paragraph',
        enabled: enabled,
        onSelected: api.setSpaceAfter,
        itemBuilder: (context) => const [
          PopupMenuItem(value: 0, height: 34, child: Text('No space after')),
          PopupMenuItem(value: 120, height: 34, child: Text('6 pt')),
          PopupMenuItem(value: 160, height: 34, child: Text('8 pt')),
          PopupMenuItem(value: 240, height: 34, child: Text('12 pt')),
          PopupMenuItem(value: 480, height: 34, child: Text('24 pt')),
        ],
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 6),
          child: Icon(
            Icons.height,
            size: 18,
            color: enabled
                ? Theme.of(context).colorScheme.onSurface
                : Theme.of(context).colorScheme.onSurface.withValues(alpha: 0.38),
          ),
        ),
      );
}

/// The styles gallery: a scrolling strip of live previews.
class _StylesGallery extends StatelessWidget {
  const _StylesGallery({
    required this.api,
    required this.enabled,
    required this.current,
  });

  final WordEditorApi api;
  final bool enabled;
  final String current;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final sheet = WordStyleSheet(theme, api.documentStyles);

    return SizedBox(
      width: 300,
      child: ListView(
        scrollDirection: Axis.horizontal,
        children: [
          for (final entry in sheet.galleryEntries)
            _styleChip(context, sheet, entry.id, entry.label),
        ],
      ),
    );
  }

  Widget _styleChip(
    BuildContext context,
    WordStyleSheet sheet,
    String id,
    String label,
  ) {
    final theme = Theme.of(context);
    final style = sheet.resolve(id);
    final active = id.toLowerCase() == current.toLowerCase();

    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 2, vertical: 4),
      child: Tooltip(
        message: 'Apply $label',
        child: InkWell(
          onTap: enabled ? () => api.applyStyle(id) : null,
          borderRadius: BorderRadius.circular(3),
          child: Container(
            width: 76,
            padding: const EdgeInsets.symmetric(horizontal: 4),
            decoration: BoxDecoration(
              color: theme.colorScheme.surface,
              border: Border.all(
                color: active ? theme.colorScheme.primary : theme.dividerColor,
                width: active ? 1.6 : 1,
              ),
              borderRadius: BorderRadius.circular(3),
            ),
            child: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                Text(
                  'AaBb',
                  maxLines: 1,
                  overflow: TextOverflow.clip,
                  style: TextStyle(
                    // Preview sizes are clamped: a 28pt Title preview would
                    // blow the ribbon's height budget.
                    fontSize: style.sizePoints.clamp(9, 15),
                    fontWeight: style.bold ? FontWeight.w700 : FontWeight.w400,
                    fontStyle: style.italic ? FontStyle.italic : FontStyle.normal,
                    color: style.color ?? theme.colorScheme.onSurface,
                  ),
                ),
                const SizedBox(height: 1),
                Text(
                  label,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.labelSmall?.copyWith(fontSize: 9),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// A small numeric stepper in twips, displayed in the user's units.
class _Stepper extends StatelessWidget {
  const _Stepper({
    required this.label,
    required this.value,
    required this.enabled,
    required this.onChanged,
    this.step = 360,
  });

  final String label;
  final int value;
  final bool enabled;
  final ValueChanged<int> onChanged;
  final int step;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 4),
      child: Column(
        mainAxisAlignment: MainAxisAlignment.center,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(label, style: theme.textTheme.labelSmall),
          const SizedBox(height: 2),
          Row(
            children: [
              _tick(context, Icons.remove, enabled ? () => onChanged((value - step).clamp(0, 1 << 20)) : null),
              SizedBox(
                width: 46,
                child: Text(
                  '${(value / kTwipsPerInch).toStringAsFixed(2)}"',
                  textAlign: TextAlign.center,
                  style: theme.textTheme.bodySmall,
                ),
              ),
              _tick(context, Icons.add, enabled ? () => onChanged(value + step) : null),
            ],
          ),
        ],
      ),
    );
  }

  Widget _tick(BuildContext context, IconData icon, VoidCallback? onTap) => InkWell(
        onTap: onTap,
        child: Container(
          padding: const EdgeInsets.all(2),
          decoration: BoxDecoration(
            border: Border.all(color: Theme.of(context).dividerColor),
            borderRadius: BorderRadius.circular(3),
          ),
          child: Icon(icon, size: 14),
        ),
      );
}
