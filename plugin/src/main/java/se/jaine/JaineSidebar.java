package se.jaine;

import javax.swing.Icon;
import javax.swing.JComponent;
import se.conciliate.extensions.store.MTStore;
import se.conciliate.extensions.ui.Sidebar;
import se.conciliate.extensions.ui.SidebarSettings;

/** Docked left sidebar hosting the JAIne chat panel. */
public final class JaineSidebar implements Sidebar {

  public static final String ID = "se.jaine.sidebar";

  private MTStore store;
  private JaineChatPanel panel;

  public void bindStore(MTStore store) {
    this.store = store;
  }

  public void unbindStore(MTStore store) {
    if (this.store == store) {
      if (panel != null) {
        panel.dispose();
        panel = null;
      }
      this.store = null;
    }
  }

  @Override
  public String getID() {
    return ID;
  }

  @Override
  public String getTitle() {
    return "JAIne";
  }

  @Override
  public Icon getIcon() {
    return null;
  }

  @Override
  public Icon getMediumIcon() {
    return null;
  }

  @Override
  public Icon getSmallIcon() {
    return null;
  }

  @Override
  public JComponent getContent() {
    if (panel == null) {
      panel = new JaineChatPanel(store);
    }
    return panel;
  }

  @Override
  public SidebarSettings getSettings() {
    return null;
  }

  @Override
  public void dispose() {
    if (panel != null) {
      panel.dispose();
      panel = null;
    }
  }
}
