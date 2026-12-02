package se.jaine;

import java.awt.BasicStroke;
import java.awt.Color;
import java.awt.Component;
import java.awt.Graphics;
import java.awt.Graphics2D;
import java.awt.RenderingHints;
import java.awt.geom.Path2D;
import java.awt.geom.RoundRectangle2D;
import javax.swing.Icon;

/** The JAIne mark (a J with a spark), drawn as vectors so it is sharp at any size and scale. */
final class JaineIcon implements Icon {
  private final int size;

  JaineIcon(int size) {
    this.size = size;
  }

  @Override
  public int getIconWidth() {
    return size;
  }

  @Override
  public int getIconHeight() {
    return size;
  }

  @Override
  public void paintIcon(Component c, Graphics g, int x, int y) {
    Graphics2D g2 = (Graphics2D) g.create();
    try {
      g2.setRenderingHint(RenderingHints.KEY_ANTIALIASING, RenderingHints.VALUE_ANTIALIAS_ON);
      g2.setRenderingHint(RenderingHints.KEY_STROKE_CONTROL, RenderingHints.VALUE_STROKE_PURE);
      g2.translate(x, y);
      double u = size / 32.0;
      g2.setColor(new Color(0x3F51B5));
      g2.fill(new RoundRectangle2D.Double(0, 0, size, size, 7 * u, 7 * u));
      g2.setColor(Color.WHITE);
      g2.setStroke(new BasicStroke((float) (4 * u), BasicStroke.CAP_ROUND, BasicStroke.JOIN_ROUND));
      Path2D j = new Path2D.Double();
      j.moveTo(14 * u, 7 * u);
      j.lineTo(14 * u, 19 * u);
      j.curveTo(14 * u, 24 * u, 11 * u, 25.5 * u, 8.5 * u, 24.5 * u);
      g2.draw(j);
      g2.setColor(new Color(0xFFD54F));
      Path2D spark = new Path2D.Double();
      double cx = 23 * u, cy = 11 * u, r = 5.5 * u, k = 1.2 * u;
      spark.moveTo(cx, cy - r);
      spark.quadTo(cx + k, cy - k, cx + r, cy);
      spark.quadTo(cx + k, cy + k, cx, cy + r);
      spark.quadTo(cx - k, cy + k, cx - r, cy);
      spark.quadTo(cx - k, cy - k, cx, cy - r);
      g2.fill(spark);
    } finally {
      g2.dispose();
    }
  }
}
