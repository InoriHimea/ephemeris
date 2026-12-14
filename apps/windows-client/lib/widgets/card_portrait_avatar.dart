import 'dart:io';
import 'package:flutter/material.dart';

/// Displays a FGO card portrait thumbnail:
/// 1. Prefers the offline `.ephpack`-extracted JPEG thumbnail (`iconPath`, 0ms, no proxy needed).
/// 2. Falls back to remote `faceUrl` (Atlas Academy CN CDN) if offline cache is absent.
/// 3. Falls back cleanly to a category/rarity placeholder icon when offline or unknown.
class CardPortraitAvatar extends StatelessWidget {
  final String? iconPath;
  final String? faceUrl;
  final String category;
  final int rarity;
  final double size;
  final bool isUnknown;

  const CardPortraitAvatar({
    super.key,
    this.iconPath,
    this.faceUrl,
    this.category = 'servant',
    this.rarity = 0,
    this.size = 44,
    this.isUnknown = false,
  });

  @override
  Widget build(BuildContext context) {
    final borderColor = isUnknown
        ? Colors.red.shade400
        : (rarity >= 4
            ? Colors.amber.shade600
            : (rarity == 3 ? Colors.blueGrey.shade300 : Colors.brown.shade300));

    Widget inner = _buildPlaceholder();
    if (!isUnknown) {
      final local = iconPath;
      if (local != null && local.isNotEmpty && File(local).existsSync()) {
        inner = Image.file(
          File(local),
          width: size,
          height: size,
          fit: BoxFit.cover,
          cacheWidth: (size * 2).round(),
          cacheHeight: (size * 2).round(),
          errorBuilder: (_, __, ___) => _buildNetworkOrPlaceholder(),
        );
      } else {
        inner = _buildNetworkOrPlaceholder();
      }
    }

    return Container(
      width: size,
      height: size,
      decoration: BoxDecoration(
        borderRadius: BorderRadius.circular(6),
        border: Border.all(color: borderColor, width: 1.5),
        color: const Color(0xFF1A2434),
      ),
      clipBehavior: Clip.antiAlias,
      child: inner,
    );
  }

  Widget _buildNetworkOrPlaceholder() {
    final url = faceUrl;
    if (url != null && url.isNotEmpty) {
      return Image.network(
        url,
        width: size,
        height: size,
        fit: BoxFit.cover,
        cacheWidth: (size * 2).round(),
        cacheHeight: (size * 2).round(),
        errorBuilder: (_, __, ___) => _buildPlaceholder(),
      );
    }
    return _buildPlaceholder();
  }

  Widget _buildPlaceholder() {
    final IconData icon;
    if (isUnknown) {
      icon = Icons.help_outline;
    } else {
      switch (category) {
        case 'craft_essence':
        case 'ce_exp':
          icon = Icons.auto_awesome;
          break;
        case 'exp':
          icon = Icons.local_fire_department;
          break;
        case 'fou':
          icon = Icons.pets;
          break;
        case 'command_code':
          icon = Icons.verified;
          break;
        default:
          icon = Icons.person;
      }
    }
    return Center(
      child: Icon(
        icon,
        size: size * 0.52,
        color: isUnknown ? Colors.red.shade300 : Colors.blueGrey.shade200,
      ),
    );
  }
}
