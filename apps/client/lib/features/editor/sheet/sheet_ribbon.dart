// The spreadsheet ribbon: tabs, groups, and every control that changes the
// workbook.
//
// Plan reference: MASTER-PLAN.md §12.6.
//
// Split from the editor page for the same reason the Word ribbon is: the page
// owns the workbook and the behaviour, this file owns the presentation and
// talks to the page only through [SheetEditorApi]. The visual primitives
// (RibbonGroup, RibbonTall, RibbonIcon) are shared with the Word ribbon
// deliberately — two ribbons in one application that do not look alike is a
// worse outcome than one import across features.
//
// The rule from the Word side holds here too: every control does something
// today. Nothing is placed as a stub for later, because a button that does
// nothing teaches the user that buttons cannot be trusted.

import 'package:flutter/material.dart';

import '../../../bridge/core_types.dart';
import '../word/word_ribbon.dart' show RibbonGroup, RibbonIcon, RibbonTall;

/// Everything the spreadsheet ribbon can ask the editor to do.
///
/// Implemented by the editor page's state.
abstract class SheetEditorApi {
  // --- what the ribbon shows as active ---

  /// Formatting of the focused cell, which is what the toggles reflect.
  SheetStyle get activeStyle;

  bool get canUndo;
  bool get canRedo;
  bool get isDirty;
  bool get hasSelection;

  /// True when the current cell sits inside a merged range.
  bool get isMerged;

  bool get filtersOn;
  bool get showFormulas;
  bool get showGridlines;
  bool get frozenHeader;
  double get zoom;

  /// A1-style description of the selection, for dialogs that name it.
  String get selectionLabel;

  // --- file and history ---
  void saveCopy();
  void undo();
  void redo();

  // --- clipboard ---
  void copySelection();
  void paste();
  void clearContents();
  void clearFormatting();

  // --- character formatting ---
  void toggleBold();
  void toggleItalic();
  void toggleUnderline();
  void setFontSize(double points);
  void growFont();
  void shrinkFont();
  void setFontColour(int? rgb);
  void setFillColour(int? rgb);

  // --- alignment ---
  void setAlign(CellAlign align);
  void toggleWrap();
  void mergeOrSplit();

  // --- structure ---
  void insertRows(int count);
  void insertCols(int count);
  void deleteRows();
  void deleteCols();

  // --- size ---
  void autoFitColumn();
  void openColumnWidth();
  void openRowHeight();

  // --- formulas ---
  void insertAggregate(String function);
  void openFunctionBrowser({String? category});
  void recalculate();
  void toggleShowFormulas();

  // --- data ---
  void sort({required bool ascending});
  void openCustomSort();
  void toggleFilter();
  void clearFilters();
  void removeDuplicates();
  void fill(FillDirection direction);

  // --- review ---
  void openFind();
  void openReplace();
  void showStatistics();
  void showRoundTripReport();

  // --- view ---
  void toggleGridlines();
  void toggleFreezeHeader();
  void setZoom(double factor);
}

enum SheetRibbonTab {
  home('Home'),
  insert('Insert'),
  layout('Page Layout'),
  formulas('Formulas'),
  data('Data'),
  review('Review'),
  view('View');

  const SheetRibbonTab(this.label);
  final String label;
}

/// The tab strip plus the active tab's controls.
class SheetRibbon extends StatelessWidget {
  const SheetRibbon({
    super.key,
    required this.api,
    required this.tab,
    required this.onTabChanged,
    required this.collapsed,
    required this.onToggleCollapsed,
  });

  final SheetEditorApi api;
  final SheetRibbonTab tab;
  final ValueChanged<SheetRibbonTab> onTabChanged;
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
            for (final t in SheetRibbonTab.values) _tab(theme, t),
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

  Widget _tab(ThemeData theme, SheetRibbonTab t) {
    final active = t == tab;
    return InkWell(
      onTap: () => onTabChanged(t),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 12),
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
            color:
                active ? theme.colorScheme.primary : theme.colorScheme.onSurface,
            fontWeight: active ? FontWeight.w600 : FontWeight.w400,
          ),
        ),
      ),
    );
  }

  Widget _body(BuildContext context) => switch (tab) {
        SheetRibbonTab.home => _HomeTab(api: api),
        SheetRibbonTab.insert => _InsertTab(api: api),
        SheetRibbonTab.layout => _LayoutTab(api: api),
        SheetRibbonTab.formulas => _FormulasTab(api: api),
        SheetRibbonTab.data => _DataTab(api: api),
        SheetRibbonTab.review => _ReviewTab(api: api),
        SheetRibbonTab.view => _ViewTab(api: api),
      };
}

// ---------------------------------------------------------------------------
// Tabs
// ---------------------------------------------------------------------------

class _HomeTab extends StatelessWidget {
  const _HomeTab({required this.api});

  final SheetEditorApi api;

  @override
  Widget build(BuildContext context) {
    final s = api.activeStyle;
    return Row(
      children: [
        RibbonGroup(
          label: 'Clipboard',
          children: [
            RibbonTall(
              icon: Icons.content_paste,
              label: 'Paste',
              tooltip: 'Paste  (Ctrl+V)',
              onPressed: api.paste,
            ),
            RibbonIcon(
              icon: Icons.copy_outlined,
              tooltip: 'Copy  (Ctrl+C)',
              onPressed: api.copySelection,
            ),
          ],
        ),
        RibbonGroup(
          label: 'Font',
          children: [
            _FontSizeBox(api: api),
            RibbonIcon(
              icon: Icons.text_increase,
              tooltip: 'Grow font',
              onPressed: api.growFont,
            ),
            RibbonIcon(
              icon: Icons.text_decrease,
              tooltip: 'Shrink font',
              onPressed: api.shrinkFont,
            ),
            RibbonIcon(
              icon: Icons.format_bold,
              tooltip: 'Bold  (Ctrl+B)',
              onPressed: api.toggleBold,
              active: s.bold,
            ),
            RibbonIcon(
              icon: Icons.format_italic,
              tooltip: 'Italic  (Ctrl+I)',
              onPressed: api.toggleItalic,
              active: s.italic,
            ),
            RibbonIcon(
              icon: Icons.format_underlined,
              tooltip: 'Underline  (Ctrl+U)',
              onPressed: api.toggleUnderline,
              active: s.underline,
            ),
            ColourButton(
              icon: Icons.format_color_text,
              tooltip: 'Font colour',
              swatch: s.fontColor,
              clearLabel: 'Automatic',
              onPick: api.setFontColour,
            ),
            ColourButton(
              icon: Icons.format_color_fill,
              tooltip: 'Fill colour',
              swatch: s.fillColor,
              clearLabel: 'No fill',
              onPick: api.setFillColour,
            ),
          ],
        ),
        RibbonGroup(
          label: 'Alignment',
          children: [
            RibbonIcon(
              icon: Icons.format_align_left,
              tooltip: 'Align left',
              onPressed: () => api.setAlign(CellAlign.left),
              active: s.align == CellAlign.left,
            ),
            RibbonIcon(
              icon: Icons.format_align_center,
              tooltip: 'Align centre',
              onPressed: () => api.setAlign(CellAlign.center),
              active: s.align == CellAlign.center,
            ),
            RibbonIcon(
              icon: Icons.format_align_right,
              tooltip: 'Align right',
              onPressed: () => api.setAlign(CellAlign.right),
              active: s.align == CellAlign.right,
            ),
            RibbonIcon(
              icon: Icons.wrap_text,
              tooltip: 'Wrap text',
              onPressed: api.toggleWrap,
              active: s.wrap,
            ),
            RibbonTall(
              icon: api.isMerged ? Icons.call_split : Icons.join_full,
              label: api.isMerged ? 'Unmerge' : 'Merge',
              tooltip: api.isMerged
                  ? 'Split the merged cell'
                  : 'Merge the selected cells into one',
              onPressed: api.mergeOrSplit,
              active: api.isMerged,
            ),
          ],
        ),
        RibbonGroup(
          label: 'Cells',
          children: [
            RibbonTall(
              icon: Icons.add_box_outlined,
              label: 'Insert',
              tooltip: 'Insert rows above the selection',
              onPressed: () => api.insertRows(1),
            ),
            RibbonTall(
              icon: Icons.indeterminate_check_box_outlined,
              label: 'Delete',
              tooltip: 'Delete the selected rows',
              onPressed: api.deleteRows,
            ),
            RibbonTall(
              icon: Icons.width_normal,
              label: 'Fit',
              tooltip: 'Size the column to its widest value',
              onPressed: api.autoFitColumn,
            ),
          ],
        ),
        RibbonGroup(
          label: 'Editing',
          children: [
            RibbonTall(
              icon: Icons.functions,
              label: 'AutoSum',
              tooltip: 'Total the selection into the cell below',
              onPressed: () => api.insertAggregate('SUM'),
            ),
            RibbonIcon(
              icon: Icons.search,
              tooltip: 'Find  (Ctrl+F)',
              onPressed: api.openFind),
            RibbonIcon(
              icon: Icons.backspace_outlined,
              tooltip: 'Clear contents  (Delete)',
              onPressed: api.clearContents,
            ),
            RibbonIcon(
              icon: Icons.format_clear,
              tooltip: 'Clear formatting',
              onPressed: api.clearFormatting,
            ),
          ],
        ),
      ],
    );
  }
}

class _InsertTab extends StatelessWidget {
  const _InsertTab({required this.api});

  final SheetEditorApi api;

  @override
  Widget build(BuildContext context) => Row(
        children: [
          RibbonGroup(
            label: 'Rows',
            children: [
              RibbonTall(
                icon: Icons.keyboard_double_arrow_up,
                label: 'Insert\nabove',
                tooltip: 'Insert blank rows above the selection',
                onPressed: () => api.insertRows(1),
              ),
              RibbonTall(
                icon: Icons.delete_outline,
                label: 'Delete\nrows',
                tooltip: 'Delete every row the selection touches',
                onPressed: api.deleteRows,
              ),
            ],
          ),
          RibbonGroup(
            label: 'Columns',
            children: [
              RibbonTall(
                icon: Icons.keyboard_double_arrow_left,
                label: 'Insert\nleft',
                tooltip: 'Insert blank columns left of the selection',
                onPressed: () => api.insertCols(1),
              ),
              RibbonTall(
                icon: Icons.delete_sweep_outlined,
                label: 'Delete\ncolumns',
                tooltip: 'Delete every column the selection touches',
                onPressed: api.deleteCols,
              ),
            ],
          ),
          RibbonGroup(
            label: 'Function',
            children: [
              RibbonTall(
                icon: Icons.functions,
                label: 'Insert\nfunction',
                tooltip: 'Browse the function library and insert one',
                onPressed: () => api.openFunctionBrowser(),
              ),
            ],
          ),
          RibbonGroup(
            label: 'Fill',
            children: [
              RibbonTall(
                icon: Icons.south,
                label: 'Fill\ndown',
                tooltip: 'Continue the pattern downwards  (Ctrl+D)',
                onPressed: () => api.fill(FillDirection.down),
              ),
              RibbonTall(
                icon: Icons.east,
                label: 'Fill\nright',
                tooltip: 'Continue the pattern rightwards  (Ctrl+R)',
                onPressed: () => api.fill(FillDirection.right),
              ),
            ],
          ),
        ],
      );
}

class _LayoutTab extends StatelessWidget {
  const _LayoutTab({required this.api});

  final SheetEditorApi api;

  @override
  Widget build(BuildContext context) => Row(
        children: [
          RibbonGroup(
            label: 'Cell size',
            children: [
              RibbonTall(
                icon: Icons.swap_horiz,
                label: 'Column\nwidth',
                tooltip: 'Set an exact width for the selected columns',
                onPressed: api.openColumnWidth,
              ),
              RibbonTall(
                icon: Icons.swap_vert,
                label: 'Row\nheight',
                tooltip: 'Set an exact height for the selected rows',
                onPressed: api.openRowHeight,
              ),
              RibbonTall(
                icon: Icons.width_normal,
                label: 'AutoFit',
                tooltip: 'Size the column to its widest value',
                onPressed: api.autoFitColumn,
              ),
            ],
          ),
          RibbonGroup(
            label: 'Panes',
            children: [
              RibbonTall(
                icon: Icons.table_rows_outlined,
                label: 'Freeze\nheader',
                tooltip: 'Keep the first row visible while scrolling',
                onPressed: api.toggleFreezeHeader,
                active: api.frozenHeader,
              ),
            ],
          ),
          RibbonGroup(
            label: 'Show',
            children: [
              RibbonTall(
                icon: Icons.grid_on,
                label: 'Gridlines',
                tooltip: 'Show or hide the cell gridlines',
                onPressed: api.toggleGridlines,
                active: api.showGridlines,
              ),
            ],
          ),
        ],
      );
}

class _FormulasTab extends StatelessWidget {
  const _FormulasTab({required this.api});

  final SheetEditorApi api;

  /// The categories the function browser can filter by. These match the
  /// grouping in the core's function library.
  static const categories = <(String, IconData)>[
    ('Math', Icons.calculate_outlined),
    ('Statistical', Icons.bar_chart),
    ('Text', Icons.text_fields),
    ('Logical', Icons.rule),
    ('Lookup', Icons.manage_search),
    ('Date', Icons.event),
  ];

  @override
  Widget build(BuildContext context) => Row(
        children: [
          RibbonGroup(
            label: 'Function library',
            children: [
              RibbonTall(
                icon: Icons.functions,
                label: 'Insert\nfunction',
                tooltip: 'Browse every function and insert one',
                onPressed: () => api.openFunctionBrowser(),
              ),
              for (final (name, icon) in categories)
                RibbonTall(
                  icon: icon,
                  label: name,
                  tooltip: '$name functions',
                  onPressed: () => api.openFunctionBrowser(category: name),
                ),
            ],
          ),
          RibbonGroup(
            label: 'AutoSum',
            children: [
              for (final f in const ['SUM', 'AVERAGE', 'COUNT', 'MAX', 'MIN'])
                RibbonIcon(
                  icon: switch (f) {
                    'SUM' => Icons.functions,
                    'AVERAGE' => Icons.horizontal_rule,
                    'COUNT' => Icons.tag,
                    'MAX' => Icons.arrow_upward,
                    _ => Icons.arrow_downward,
                  },
                  tooltip: 'Insert $f below the selection',
                  onPressed: () => api.insertAggregate(f),
                ),
            ],
          ),
          RibbonGroup(
            label: 'Auditing',
            children: [
              RibbonTall(
                icon: Icons.visibility_outlined,
                label: 'Show\nformulas',
                tooltip: 'Show each formula instead of its result',
                onPressed: api.toggleShowFormulas,
                active: api.showFormulas,
              ),
              RibbonTall(
                icon: Icons.refresh,
                label: 'Calculate\nnow',
                tooltip: 'Recalculate the whole sheet',
                onPressed: api.recalculate,
              ),
            ],
          ),
        ],
      );
}

class _DataTab extends StatelessWidget {
  const _DataTab({required this.api});

  final SheetEditorApi api;

  @override
  Widget build(BuildContext context) => Row(
        children: [
          RibbonGroup(
            label: 'Sort',
            children: [
              RibbonTall(
                icon: Icons.arrow_downward,
                label: 'A to Z',
                tooltip: 'Sort the selection ascending',
                onPressed: () => api.sort(ascending: true),
              ),
              RibbonTall(
                icon: Icons.arrow_upward,
                label: 'Z to A',
                tooltip: 'Sort the selection descending',
                onPressed: () => api.sort(ascending: false),
              ),
              RibbonTall(
                icon: Icons.sort,
                label: 'Custom\nsort',
                tooltip: 'Choose the column, order and header row',
                onPressed: api.openCustomSort,
              ),
            ],
          ),
          RibbonGroup(
            label: 'Filter',
            children: [
              RibbonTall(
                icon: Icons.filter_alt_outlined,
                label: 'Filter',
                tooltip: 'Add a filter arrow to each column header',
                onPressed: api.toggleFilter,
                active: api.filtersOn,
              ),
              RibbonTall(
                icon: Icons.filter_alt_off_outlined,
                label: 'Clear',
                tooltip: 'Show every row again, keeping the arrows',
                onPressed: api.clearFilters,
              ),
            ],
          ),
          RibbonGroup(
            label: 'Data tools',
            children: [
              RibbonTall(
                icon: Icons.content_copy_outlined,
                label: 'Remove\nduplicates',
                tooltip: 'Delete rows whose selected columns repeat',
                onPressed: api.removeDuplicates,
              ),
            ],
          ),
        ],
      );
}

class _ReviewTab extends StatelessWidget {
  const _ReviewTab({required this.api});

  final SheetEditorApi api;

  @override
  Widget build(BuildContext context) => Row(
        children: [
          RibbonGroup(
            label: 'Find',
            children: [
              RibbonTall(
                icon: Icons.search,
                label: 'Find',
                tooltip: 'Find a value  (Ctrl+F)',
                onPressed: api.openFind,
              ),
              RibbonTall(
                icon: Icons.find_replace,
                label: 'Replace',
                tooltip: 'Find and replace  (Ctrl+H)',
                onPressed: api.openReplace,
              ),
            ],
          ),
          RibbonGroup(
            label: 'Workbook',
            children: [
              RibbonTall(
                icon: Icons.insights_outlined,
                label: 'Statistics',
                tooltip: 'Count the cells, formulas and errors on this sheet',
                onPressed: api.showStatistics,
              ),
              RibbonTall(
                icon: Icons.verified_outlined,
                label: 'Save\nsafety',
                tooltip: 'What this file contains that we do not model, and '
                    'how saving will treat it',
                onPressed: api.showRoundTripReport,
              ),
            ],
          ),
        ],
      );
}

class _ViewTab extends StatelessWidget {
  const _ViewTab({required this.api});

  final SheetEditorApi api;

  @override
  Widget build(BuildContext context) => Row(
        children: [
          RibbonGroup(
            label: 'Show',
            children: [
              RibbonTall(
                icon: Icons.grid_on,
                label: 'Gridlines',
                tooltip: 'Show or hide the cell gridlines',
                onPressed: api.toggleGridlines,
                active: api.showGridlines,
              ),
              RibbonTall(
                icon: Icons.visibility_outlined,
                label: 'Formulas',
                tooltip: 'Show each formula instead of its result',
                onPressed: api.toggleShowFormulas,
                active: api.showFormulas,
              ),
            ],
          ),
          RibbonGroup(
            label: 'Window',
            children: [
              RibbonTall(
                icon: Icons.table_rows_outlined,
                label: 'Freeze\nheader',
                tooltip: 'Keep the first row visible while scrolling',
                onPressed: api.toggleFreezeHeader,
                active: api.frozenHeader,
              ),
            ],
          ),
          RibbonGroup(
            label: 'Zoom',
            children: [
              RibbonIcon(
                icon: Icons.zoom_out,
                tooltip: 'Zoom out',
                onPressed: () => api.setZoom(api.zoom - 0.1),
              ),
              _ZoomLabel(api: api),
              RibbonIcon(
                icon: Icons.zoom_in,
                tooltip: 'Zoom in',
                onPressed: () => api.setZoom(api.zoom + 0.1),
              ),
              RibbonIcon(
                icon: Icons.youtube_searched_for,
                tooltip: 'Back to 100%',
                onPressed: () => api.setZoom(1.0),
              ),
            ],
          ),
        ],
      );
}

// ---------------------------------------------------------------------------
// Shared controls
// ---------------------------------------------------------------------------

/// The font-size box, editable like Excel's rather than a fixed dropdown.
class _FontSizeBox extends StatelessWidget {
  const _FontSizeBox({required this.api});

  final SheetEditorApi api;

  static const sizes = <double>[
    8, 9, 10, 11, 12, 14, 16, 18, 20, 24, 28, 36, 48, 72,
  ];

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final current = api.activeStyle.fontSize ?? 11.0;
    return SizedBox(
      width: 62,
      height: 28,
      child: DropdownButtonFormField<double>(
        initialValue: sizes.contains(current) ? current : null,
        isDense: true,
        decoration: InputDecoration(
          isDense: true,
          contentPadding: const EdgeInsets.symmetric(horizontal: 6, vertical: 4),
          border: OutlineInputBorder(borderRadius: BorderRadius.circular(3)),
          hintText: current.toStringAsFixed(0),
        ),
        style: theme.textTheme.bodySmall,
        items: [
          for (final z in sizes)
            DropdownMenuItem(value: z, child: Text(z.toStringAsFixed(0))),
        ],
        onChanged: (v) => v == null ? null : api.setFontSize(v),
      ),
    );
  }
}

class _ZoomLabel extends StatelessWidget {
  const _ZoomLabel({required this.api});

  final SheetEditorApi api;

  @override
  Widget build(BuildContext context) => SizedBox(
        width: 46,
        child: Text(
          '${(api.zoom * 100).round()}%',
          textAlign: TextAlign.center,
          style: Theme.of(context).textTheme.labelMedium,
        ),
      );
}

/// A colour button with Excel's standard palette underneath it.
///
/// Public because the formula bar row uses it too.
class ColourButton extends StatelessWidget {
  const ColourButton({
    super.key,
    required this.icon,
    required this.tooltip,
    required this.swatch,
    required this.clearLabel,
    required this.onPick,
  });

  final IconData icon;
  final String tooltip;

  /// `0xRRGGBB`, or null for none.
  final int? swatch;
  final String clearLabel;
  final void Function(int?) onPick;

  /// Excel's standard-colours row plus the greys people actually reach for.
  static const palette = <int>[
    0xC00000, 0xFF0000, 0xFFC000, 0xFFFF00, 0x92D050, 0x00B050,
    0x00B0F0, 0x0070C0, 0x002060, 0x7030A0,
    0x000000, 0x404040, 0x808080, 0xBFBFBF, 0xD9D9D9, 0xFFFFFF,
  ];

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Tooltip(
      message: tooltip,
      child: SizedBox(
        width: 34,
        height: 34,
        child: PopupMenuButton<int>(
          tooltip: '',
          padding: EdgeInsets.zero,
          position: PopupMenuPosition.under,
          itemBuilder: (context) => [
            PopupMenuItem(
              value: -1,
              height: 36,
              child: Row(
                children: [
                  const Icon(Icons.format_color_reset, size: 16),
                  const SizedBox(width: 8),
                  Text(clearLabel),
                ],
              ),
            ),
            PopupMenuItem(
              enabled: false,
              height: 96,
              padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
              child: SizedBox(
                width: 200,
                child: Wrap(
                  spacing: 4,
                  runSpacing: 4,
                  children: [
                    for (final rgb in palette)
                      InkWell(
                        onTap: () {
                          Navigator.of(context).pop();
                          onPick(rgb);
                        },
                        child: Container(
                          width: 20,
                          height: 20,
                          decoration: BoxDecoration(
                            color: Color(0xFF000000 | rgb),
                            border: Border.all(
                              color: rgb == swatch
                                  ? theme.colorScheme.primary
                                  : theme.dividerColor,
                              width: rgb == swatch ? 2 : 1,
                            ),
                          ),
                        ),
                      ),
                  ],
                ),
              ),
            ),
          ],
          onSelected: (v) => onPick(v == -1 ? null : v),
          child: Column(
            mainAxisAlignment: MainAxisAlignment.center,
            children: [
              Icon(icon, size: 18),
              Container(
                width: 18,
                height: 3,
                margin: const EdgeInsets.only(top: 1),
                color: swatch == null
                    ? theme.colorScheme.outlineVariant
                    : Color(0xFF000000 | swatch!),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
