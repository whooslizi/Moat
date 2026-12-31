package app.moat.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.material3.LocalContentColor
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.unit.dp

/**
 * Bottom-nav symbols, drawn as paths instead of an icon library or font glyphs:
 * no APK cost, and the same look on every font (like the ✓/✕ power button).
 * All coordinates are on a 24×24 grid.
 */
@Composable
fun TabIcon(name: String, modifier: Modifier = Modifier) {
    val c = LocalContentColor.current
    Canvas(modifier.size(24.dp)) {
        val s = size.width / 24f
        fun p(v: Float) = v * s
        fun o(x: Float, y: Float) = Offset(p(x), p(y))
        val stroke = Stroke(width = 2f * s, cap = StrokeCap.Round, join = StrokeJoin.Round)
        when (name) {
            "Home" -> drawPath(Path().apply { // house
                moveTo(p(12f), p(3.5f)); lineTo(p(20.5f), p(11f)); lineTo(p(20.5f), p(20.5f))
                lineTo(p(3.5f), p(20.5f)); lineTo(p(3.5f), p(11f)); close()
            }, c, style = stroke)
            "DNS" -> { // globe: circle, equator, meridian
                drawCircle(c, radius = p(8.5f), center = o(12f, 12f), style = stroke)
                drawLine(c, o(3.5f, 12f), o(20.5f, 12f), strokeWidth = 2f * s, cap = StrokeCap.Round)
                drawOval(c, topLeft = o(8.5f, 3.5f), size = Size(p(7f), p(17f)), style = stroke)
            }
            "Apps" -> for (t in listOf(o(4f, 4f), o(13.5f, 4f), o(4f, 13.5f), o(13.5f, 13.5f)))
                drawRoundRect(c, topLeft = t, size = Size(p(6.5f), p(6.5f)), cornerRadius = CornerRadius(p(1.5f)))
            "WireGuard" -> drawPath(Path().apply { // shield
                moveTo(p(12f), p(3f)); lineTo(p(19.5f), p(5.5f)); lineTo(p(19.5f), p(11f))
                cubicTo(p(19.5f), p(16f), p(16f), p(19.5f), p(12f), p(21f))
                cubicTo(p(8f), p(19.5f), p(4.5f), p(16f), p(4.5f), p(11f))
                lineTo(p(4.5f), p(5.5f)); close()
            }, c, style = stroke)
            "Tailscale" -> { // three nodes, fully linked
                val n = listOf(o(7.5f, 7.5f), o(16.5f, 7.5f), o(12f, 16.5f))
                for ((a, b) in listOf(0 to 1, 0 to 2, 1 to 2))
                    drawLine(c, n[a], n[b], strokeWidth = 1.6f * s, cap = StrokeCap.Round)
                n.forEach { drawCircle(c, radius = p(2.6f), center = it) }
            }
        }
    }
}
