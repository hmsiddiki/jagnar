// "Pair a computer" (PLAN-MOBILE step 5): the phone scans the QR code a Jagnar computer shows under Servers, Remote
// access, Pair a device, or takes its code typed in; the computer then lists this phone under its paired devices, by
// the name given here. The pairing (key included) is kept in the secret store by Machines.

import 'package:material_ui/material_ui.dart';
import 'package:mobile_scanner/mobile_scanner.dart';

import '../theme.dart';
import 'machines.dart';
import 'rust/api/machines.dart' show PairLink, PairedMachine;

/// The camera view that hands each QR code it reads to `onCode`; tests give their own.
typedef ScannerView = Widget Function(void Function(String text) onCode);

Widget cameraScanner(void Function(String text) onCode) => MobileScanner(
  controller: MobileScannerController(formats: const [BarcodeFormat.qrCode]),
  onDetect: (capture) {
    for (final b in capture.barcodes) {
      final text = b.rawValue;
      if (text != null && text.isNotEmpty) return onCode(text);
    }
  },
);

/// Opens "Pair a computer"; gives the machine paired with, or null when the owner went back.
Future<PairedMachine?> openPairing(BuildContext context, Machines machines, {ScannerView? scanner}) {
  return Navigator.of(context).push<PairedMachine>(
    MaterialPageRoute(
      builder: (_) => PairScreen(machines: machines, scanner: scanner ?? cameraScanner),
    ),
  );
}

class PairScreen extends StatefulWidget {
  const PairScreen({super.key, required this.machines, required this.scanner});
  final Machines machines;
  final ScannerView scanner;

  @override
  State<PairScreen> createState() => _PairScreenState();
}

class _PairScreenState extends State<PairScreen> {
  final _code = TextEditingController();
  final _name = TextEditingController(text: 'Android phone');
  bool _pairing = false;
  String? _error;

  /// The relay a scanned code named (empty: Jagnar's own); a typed code always goes through Jagnar's own.
  String _scannedRelay = '';
  String _scannedCode = '';

  @override
  void dispose() {
    _code.dispose();
    _name.dispose();
    super.dispose();
  }

  void _scanned(String text) {
    if (_pairing) return;
    final PairLink link;
    try {
      link = widget.machines.readLink(text);
    } catch (e) {
      setState(() => _error = '$e');
      return;
    }
    // The camera keeps reading the same code: pair once for it.
    if (link.code == _scannedCode) return;
    _scannedCode = link.code;
    _scannedRelay = link.relay;
    _code.text = link.code;
    _pair(link);
  }

  void _typed() {
    final PairLink link;
    try {
      link = widget.machines.readLink(_code.text);
    } catch (e) {
      setState(() => _error = '$e');
      return;
    }
    // The code shown with a scanned relay stays on that relay; another code typed goes through Jagnar's own.
    _pair(link.code == _scannedCode ? PairLink(relay: _scannedRelay, code: link.code) : link);
  }

  Future<void> _pair(PairLink link) async {
    if (_name.text.trim().isEmpty) {
      setState(() => _error = 'Give this phone a name: the computer lists it by that name.');
      return;
    }
    setState(() {
      _pairing = true;
      _error = null;
    });
    try {
      final m = await widget.machines.pair(link, _name.text);
      if (mounted) Navigator.of(context).pop(m);
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _pairing = false;
        _error = '$e';
        // The same code can be tried again (a code is good for one try, so mostly a new one is needed).
        _scannedCode = '';
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context).textTheme;
    return Scaffold(
      appBar: AppBar(title: const Text('Pair a computer')),
      body: SafeArea(
        child: SingleChildScrollView(
          padding: const EdgeInsets.all(Space.edge),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Text(
                'On the computer: Servers, Remote access, Pair a device. Scan the QR code it shows, or type its code.',
                style: t.bodyMedium,
              ),
              const SizedBox(height: Space.s4),
              // A square the size of a hand-held code: the fields stay in view under it on small phones.
              Center(
                child: ClipRRect(
                  borderRadius: BorderRadius.circular(12),
                  child: SizedBox.square(
                    dimension: 260,
                    child: _pairing ? const Center(child: CircularProgressIndicator()) : widget.scanner(_scanned),
                  ),
                ),
              ),
              const SizedBox(height: Space.s4),
              TextField(
                key: const Key('pair-code'),
                controller: _code,
                enabled: !_pairing,
                // No forced capitals: the field also takes a whole pairing link, and codes read in any case.
                autocorrect: false,
                decoration: const InputDecoration(labelText: 'Code', hintText: 'K7QF-29MX-T4HD'),
                onSubmitted: (_) => _typed(),
              ),
              const SizedBox(height: Space.s3),
              TextField(
                key: const Key('pair-name'),
                controller: _name,
                enabled: !_pairing,
                maxLength: 60,
                decoration: const InputDecoration(labelText: "This phone's name, as the computer lists it"),
              ),
              if (_error != null) ...[
                const SizedBox(height: Space.s2),
                Text(
                  _error!,
                  key: const Key('pair-error'),
                  style: t.bodySmall?.copyWith(color: Theme.of(context).colorScheme.error),
                ),
              ],
              const SizedBox(height: Space.s4),
              FilledButton(
                key: const Key('pair-button'),
                onPressed: _pairing ? null : _typed,
                child: Text(_pairing ? 'Pairing…' : 'Pair'),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
