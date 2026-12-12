package se.jaine;

import static org.junit.jupiter.api.Assertions.*;

import java.util.List;
import org.junit.jupiter.api.Test;
import se.jaine.MentionPopup.Mention;
import se.jaine.MentionPopup.Token;

class MentionPopupTest {
  private static Mention m(String id, String title) {
    return new Mention(id, title, "ROLE", null);
  }

  @Test
  void theWordAfterAtIsFoundOnlyAtTheStartOfAWord() {
    assertEquals(new Token(0, "handl"), MentionPopup.token("@handl", 6));
    assertEquals(new Token(7, ""), MentionPopup.token("Vem är @", 8));
    assertEquals(new Token(4, "ha"), MentionPopup.token("Hej @ha", 7));
    assertNull(MentionPopup.token("mail@handl", 10), "an address is not a mention");
    assertNull(MentionPopup.token("@handl klar", 11), "the word ended at the space");
    assertNull(MentionPopup.token("Hej", 3));
    assertNull(MentionPopup.token("", 0));
  }

  @Test
  void titlesThatBeginWithTheQueryComeFirst() {
    List<Mention> all = List.of(m("3", "Produktansvarig handläggare"), m("2", "Handläggare ServiceNow"),
        m("1", "Handläggare"), m("4", "Release"));
    List<Mention> found = MentionPopup.filter(all, "handl", 10);
    assertEquals(List.of("1", "2", "3"), found.stream().map(Mention::uuid).toList());
    assertEquals(2, MentionPopup.filter(all, "handl", 2).size());
    assertEquals(4, MentionPopup.filter(all, "", 10).size());
    assertTrue(MentionPopup.filter(all, "xyz", 10).isEmpty());
  }
}
