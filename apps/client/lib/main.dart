// OneDoc client.
//
// Plan reference: MASTER-PLAN.md §7 (presentation layer), §12.10 (shell).
//
// Note the imports: no dart:io, no dart:ffi. All platform specifics live
// behind bridge/core.dart, which is what lets this file compile for web.

import 'package:flutter/material.dart';

import 'features/home/home_page.dart';

void main() {
  runApp(const OneDocApp());
}

class OneDocApp extends StatelessWidget {
  const OneDocApp({super.key});

  @override
  Widget build(BuildContext context) {
    const seed = Color(0xFF2D6CDF);
    return MaterialApp(
      title: 'OneDoc',
      debugShowCheckedModeBanner: false,
      theme: ThemeData(
        colorScheme: ColorScheme.fromSeed(seedColor: seed),
        useMaterial3: true,
      ),
      darkTheme: ThemeData(
        colorScheme: ColorScheme.fromSeed(
          seedColor: seed,
          brightness: Brightness.dark,
        ),
        useMaterial3: true,
      ),
      // Honour the OS setting; per-document overrides land with the viewer.
      themeMode: ThemeMode.system,
      home: const HomePage(),
    );
  }
}
