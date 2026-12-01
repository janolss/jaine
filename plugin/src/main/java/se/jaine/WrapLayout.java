package se.jaine;

import java.awt.Container;
import java.awt.Dimension;
import java.awt.FlowLayout;
import java.awt.Insets;

/** A flow layout that moves components to a new row when the width runs out. */
final class WrapLayout extends FlowLayout {
  WrapLayout(int align, int hgap, int vgap) {
    super(align, hgap, vgap);
  }

  @Override public Dimension preferredLayoutSize(Container target) {
    return size(target, true);
  }

  @Override public Dimension minimumLayoutSize(Container target) {
    Dimension minimum = size(target, false);
    minimum.width -= getHgap() + 1;
    return minimum;
  }

  private Dimension size(Container target, boolean preferred) {
    synchronized (target.getTreeLock()) {
      int available = target.getWidth();
      if (available == 0) available = Integer.MAX_VALUE;
      Insets insets = target.getInsets();
      int horizontal = insets.left + insets.right + getHgap() * 2;
      int maxWidth = available - horizontal;
      int width = 0;
      int rowWidth = 0;
      int rowHeight = 0;
      int height = insets.top + insets.bottom + getVgap() * 2;
      for (int i = 0; i < target.getComponentCount(); i++) {
        var component = target.getComponent(i);
        if (!component.isVisible()) continue;
        Dimension d = preferred ? component.getPreferredSize() : component.getMinimumSize();
        if (rowWidth > 0 && rowWidth + d.width > maxWidth) {
          width = Math.max(width, rowWidth);
          height += rowHeight + getVgap();
          rowWidth = 0;
          rowHeight = 0;
        }
        if (rowWidth > 0) rowWidth += getHgap();
        rowWidth += d.width;
        rowHeight = Math.max(rowHeight, d.height);
      }
      width = Math.max(width, rowWidth);
      height += rowHeight;
      return new Dimension(width + horizontal, height);
    }
  }
}
