// Shell smoke tests. Plan reference: MASTER-PLAN.md section 17 (UI layer).
//
// These run on the Dart VM without the native core, so they assert the
// DEGRADED path: the shell must render and stay usable when the core is
// missing, never crash. That is the behaviour a user gets on a broken install.

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:onedoc_client/main.dart';
import 'package:onedoc_client/bridge/core_ffi.dart';

void main() {
  testWidgets('shell renders without the native core', (tester) async {
    await tester.pumpWidget(const OneDocApp());
    await tester.pump();

    expect(find.text('OneDoc - core diagnostics'), findsNothing);
    expect(find.byType(Scaffold), findsOneWidget);
    // The status card must be present in one state or the other.
    expect(find.byType(Card), findsOneWidget);
  });

  test('format codes match the Rust wire contract', () {
    // Mirrors the assertions in core/ffi/src/lib.rs. If these two ever
    // disagree, a deployed client silently misreads formats.
    expect(DocFormat.unknown.code, 0);
    expect(DocFormat.pdf.code, 1);
    expect(DocFormat.docx.code, 2);
    expect(DocFormat.xlsx.code, 3);
    expect(DocFormat.csv.code, 23);
    expect(DocFormat.tar.code, 31);
  });

  test('status codes match the Rust wire contract', () {
    expect(CoreStatus.ok.code, 0);
    expect(CoreStatus.nullPointer.code, -1);
    expect(CoreStatus.invalidUtf8.code, -2);
    expect(CoreStatus.internalError.code, -3);
    expect(CoreStatus.abiMismatch.code, -4);
  });

  test('unknown codes degrade instead of throwing', () {
    expect(DocFormat.fromCode(9999), DocFormat.unknown);
    expect(CoreStatus.fromCode(9999), CoreStatus.internalError);
    expect(DocKind.fromCode(9999), DocKind.text);
  });

  test('sniff window matches the Rust constant', () {
    expect(OneDocCore.sniffWindowBytes, 4096);
  });
}
