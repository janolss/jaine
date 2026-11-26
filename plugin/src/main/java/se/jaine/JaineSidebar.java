package se.jaine;

import javax.swing.Icon;
import javax.swing.JComponent;
import se.conciliate.extensions.ui.Sidebar;
import se.conciliate.extensions.ui.SidebarSettings;

/** Docked left sidebar hosting the JAIne chat panel. */
public final class JaineSidebar implements Sidebar {

  public static final String ID = "se.jaine.sidebar";

  private final JaineChatPanel panel = new JaineChatPanel();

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
    return panel;
  }

  @Override
  public SidebarSettings getSettings() {
    return null;
  }

  @Override
  public void dispose() {
    // Chat panel has no external resources beyond HTTP client
  }
}
